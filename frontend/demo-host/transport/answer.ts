// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { DEMO_ALLOWED_VIEWS, DEMO_UNAVAILABLE_VIEW } from "../demo-views";
import { emptyRead } from "./classify";
import type { AnswerKind } from "./log";
import {
    AGENT_BLOCK_IDS,
    AGENTS,
    DEMO,
    type DemoStoryState,
    seedAgentLines,
    seedEditorFile,
    seedKanban,
    seedObjects,
    seedStageCounts,
    seededCreatedBlock,
    spikeWidgets,
} from "./seed";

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
    story: DemoStoryState;
} {
    const seed = mode === "seed" ? seedObjects() : new Map<string, Obj>();
    const copy = new Map<string, Obj>(seed);
    const seeded = new Set(seed.keys());
    let blockSeq = 0;
    return {
        get: (oref) => copy.get(oref),
        put(obj) {
            const oref = `${String(obj.otype)}:${String(obj.oid)}`;
            copy.set(oref, obj);
        },
        seeded: (oref) => seeded.has(oref),
        nextBlockId: () => `block-made-${++blockSeq}`,
        story: { paymentProvider: null, movedCard: false },
    };
}

export type DemoStore = ReturnType<typeof createStore>;

/** One service call's answer. `store` is updated when a write carries an object. */
export function answerService(call: ServiceCall, store: DemoStore, mode: "empty" | "seed"): ServiceAnswer {
    const { service, method, args } = call;
    if (service === "object" && method === "GetObject") return answerGet(String(args[0] ?? ""), store);
    if (service === "object" && method === "CreateBlock") return answerCreateBlock(args[0], store, mode);
    if (service === "object" && method === "UpdateObject") return answerUpdate(args[0], store);
    if (service === "object" && method === "UpdateObjectMeta") return answerUpdateMeta(args[0], args[1], store);
    if (service === "client" && method === "GetClientData") return answerRow(store, `client:${DEMO.client}`);
    if (service === "window" && method === "GetWindow") return answerRow(store, `window:${String(args[0] ?? DEMO.window)}`);
    if (service === "window" && method === "CreateWindow") return answerRow(store, `window:${DEMO.window}`);
    if (service === "workspace" && method === "GetWorkspace") return answerRow(store, `workspace:${String(args[0] ?? DEMO.workspace)}`);
    if (service === "block" && method === "GetControllerStatus") return answerController(String(args[0] ?? ""), mode);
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

function answerCreateBlock(def: unknown, store: DemoStore, mode: "empty" | "seed"): ServiceAnswer {
    if (mode === "empty") return { body: { data: null }, answer: "empty" };
    const requestedMeta = (def as { meta?: Obj } | null)?.meta ?? {};
    const requestedView = typeof requestedMeta.view === "string" ? requestedMeta.view : "";
    const seeded = seededCreatedBlock(def);
    const leftOut = Boolean(requestedView) && !DEMO_ALLOWED_VIEWS.has(requestedView);
    const meta: Obj = leftOut
        ? { view: DEMO_UNAVAILABLE_VIEW, "demo-unavailable:view": requestedView }
        : seeded?.meta ?? requestedMeta;
    const oid = seeded?.oid ?? (leftOut ? `block-left-out-${store.nextBlockId()}` : store.nextBlockId());
    const obj: Obj = { otype: "block", oid, version: 1, meta, parentoref: `tab:${DEMO.tab}` };
    store.put(obj);
    return {
        body: { data: oid, updates: [{ updatetype: "update", otype: "block", oid, obj }] },
        answer: seeded ? "seed" : "shape",
        target: `block:${oid}`,
    };
}

function answerController(blockId: string, mode: "empty" | "seed"): ServiceAnswer {
    if (mode === "empty") return { body: { data: null }, answer: "empty" };
    const agent = AGENTS.find((row) => row.blockId === blockId);
    if (!agent) return { body: { data: null }, answer: "empty" };
    return {
        body: { data: { is_agent_pane: true, turn_active: agent.state === "working", shellprocstatus: "running" } },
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
        if (value === null) delete nextMeta[name];
        else nextMeta[name] = value;
    }
    store.put({ ...existing, meta: nextMeta });
    return { body: { data: null }, answer: "copy", target: key };
}

/** One RPC's `data`. A challenge needs a nonce; the full config needs the two widgets the tour clicks. */
export function answerRpc(
    command: string,
    mode: "empty" | "seed",
    data?: unknown,
    store?: DemoStore
): { data: unknown; answer: AnswerKind; notice?: string } {
    if (command === "operator.challenge") return { data: { nonce: "demo-nonce" }, answer: "shape" };
    if (command === "getfullconfig" && mode === "seed") {
        return { data: { settings: {}, widgets: spikeWidgets(), connections: {} }, answer: "shape" };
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
        if (updated.answer === "copy") return { data: null, answer: "copy" };
    }
    if (command === "agentinput" && data && typeof data === "object") {
        return { data: null, answer: "empty", notice: "This is a demo — nothing you type leaves the page." };
    }
    if (command === "agentanswer" && store && data && typeof data === "object") {
        const answers = (data as { answers?: Record<string, unknown> }).answers ?? {};
        const selected = Object.values(answers)[0];
        const provider = Array.isArray(selected) ? selected[0] : selected;
        if (typeof provider === "string" && provider.trim()) {
            store.story.paymentProvider = provider.trim();
            return { data: null, answer: "copy" };
        }
        return { data: null, answer: "empty" };
    }
    if (command === "kanban.act" && store && data && typeof data === "object") {
        const req = data as { action?: string; id?: string; agent?: string; text?: string };
        if (req.action === "move" && req.id === "demo-task-2" && req.agent === "web-frontend") {
            store.story.movedCard = true;
            return { data: { ok: true, id: "demo-task-2" }, answer: "copy" };
        }
        if (req.action === "answer" && req.id === "demo-task-5" && typeof req.text === "string") {
            const lower = req.text.toLowerCase();
            const provider = lower.includes("stripe")
                ? "Stripe"
                : lower.includes("paypal")
                  ? "PayPal"
                  : lower.includes("manual") || lower.includes("double")
                    ? "Manual test double"
                    : "Manual test double";
            store.story.paymentProvider = provider;
            return { data: { ok: true, id: "demo-task-5" }, answer: "copy" };
        }
        if (req.action === "move") {
            return {
                data: { ok: false },
                answer: "empty",
                notice: "Only the cart-total build card moves in this demo; the other cards snap back.",
            };
        }
        return { data: { ok: false }, answer: "empty", notice: "Changes are off in the demo." };
    }
    const seeded = seededRpc(command, data as Obj | undefined, store);
    if (seeded) return seeded;
    if (commandLooksLikeRead(command) || command.includes(".") || command.includes(":")) {
        return { data: emptyRead(command), answer: "empty" };
    }
    return { data: null, answer: "empty" };
}

function seededRpc(command: string, data?: Obj, store?: DemoStore): { data: unknown; answer: AnswerKind } | null {
    if (command === "agent.tracked-blocks") return { data: { block_ids: AGENT_BLOCK_IDS }, answer: "seed" };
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
        const file = seedEditorFile();
        if (typeof data?.path === "string" && data.path !== file.path) return null;
        return {
            data: {
                content: file.content,
                encoding: "utf-8",
                bom: "none",
                line_ending: "lf",
                had_decode_errors: false,
                read_only: true,
            },
            answer: "seed",
        };
    }
    if (command === "blockfile:line_count" || command === "blockfile:read_range") {
        let lines = seedAgentLines(Date.now(), store?.story);
        if (typeof location !== "undefined" && location.search.includes("noquestion=1")) {
            lines = lines.filter((line) => !line.includes('"AskUserQuestion"'));
        }
        if (command === "blockfile:line_count") {
            const blockId = typeof data?.block_id === "string" ? data.block_id : DEMO.agentBlock;
            return { data: { count: lines.length, stream: `b:${blockId}`, gen: "demo-gen-1" }, answer: "seed" };
        }
        const offset = typeof data?.offset === "number" ? data.offset : 0;
        const limit = typeof data?.limit === "number" ? data.limit : lines.length;
        const blockId = typeof data?.block_id === "string" ? data.block_id : DEMO.agentBlock;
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

function fileProbe(data?: Obj): Obj | null {
    const file = seedEditorFile();
    if (typeof data?.path === "string" && data.path !== file.path) return null;
    return {
        size: file.content.length,
        mtime: 1_790_000_000_000,
        kind: "text",
        mime: "text/plain",
        text: { encoding: "utf-8", bom: "none" },
        read_only: true,
    };
}
