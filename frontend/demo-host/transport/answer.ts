// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { emptyRead } from "./classify";
import type { AnswerKind } from "./log";
import { DEMO, seedObjects, spikeWidgets } from "./seed";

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
    };
}

export type DemoStore = ReturnType<typeof createStore>;

/** One service call's answer. `store` is updated when a write carries an object. */
export function answerService(call: ServiceCall, store: DemoStore, mode: "empty" | "seed"): ServiceAnswer {
    const { service, method, args } = call;
    if (service === "object" && method === "GetObject") return answerGet(String(args[0] ?? ""), store);
    if (service === "object" && method === "CreateBlock") return answerCreateBlock(args[0], store, mode);
    if (service === "object" && method === "UpdateObject") return answerUpdate(args[0], store);
    if (service === "client" && method === "GetClientData") return answerRow(store, `client:${DEMO.client}`);
    if (service === "window" && method === "GetWindow") return answerRow(store, `window:${String(args[0] ?? DEMO.window)}`);
    if (service === "window" && method === "CreateWindow") return answerRow(store, `window:${DEMO.window}`);
    if (service === "workspace" && method === "GetWorkspace") return answerRow(store, `workspace:${String(args[0] ?? DEMO.workspace)}`);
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
    const meta = (def as { meta?: Obj } | null)?.meta ?? {};
    const oid = store.nextBlockId();
    const obj: Obj = { otype: "block", oid, version: 1, meta, parentoref: `tab:${DEMO.tab}` };
    store.put(obj);
    return {
        body: { data: oid, updates: [{ updatetype: "update", otype: "block", oid, obj }] },
        answer: "shape",
        target: `block:${oid}`,
    };
}

function answerUpdate(value: unknown, store: DemoStore): ServiceAnswer {
    if (value && typeof value === "object" && "otype" in value && "oid" in value) store.put(value as Obj);
    return { body: { data: null }, answer: "empty" };
}

/** One RPC's `data`. A challenge needs a nonce; the full config needs the two widgets the tour clicks. */
export function answerRpc(command: string, mode: "empty" | "seed"): { data: unknown; answer: AnswerKind } {
    if (command === "operator.challenge") return { data: { nonce: "demo-nonce" }, answer: "shape" };
    if (command === "getfullconfig" && mode === "seed") return { data: { settings: {}, widgets: spikeWidgets() }, answer: "shape" };
    if (commandLooksLikeRead(command) || command.includes(".")) return { data: emptyRead(command), answer: "empty" };
    return { data: null, answer: "empty" };
}
