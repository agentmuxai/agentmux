// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { answerRpc, createStore, type DemoStore } from "./answer";
import { installDemoTransport } from "./fake-transport";
import { MAX_TURN_MS } from "./mock-work";
import { createMemory, demoVersion, openMemory, SAVE_DELAY_MS, SAVE_KEY } from "./persist";
import { seedRuntime } from "./seed";

const WEB = "demo-agent-web-frontend";
const CODEX = "demo-agent-totals-service";

type Line = { type: string; message?: { content: string } };

function memoryStorage(): Storage {
    const held = new Map<string, string>();
    return {
        get length() {
            return held.size;
        },
        clear: () => held.clear(),
        getItem: (key) => held.get(key) ?? null,
        key: (i) => [...held.keys()][i] ?? null,
        removeItem: (key) => void held.delete(key),
        setItem: (key, value) => void held.set(key, value),
    };
}

/** A page of the demo: its store, saving to `storage` as the transport has it do. */
function page(storage: Storage) {
    const memory = createMemory(storage);
    const store = createStore("seed");
    const restored = memory.load(store);
    store.io.emit = () => memory.changed(store);
    const rpc = (command: string, data: Record<string, unknown>) => {
        const answered = answerRpc(command, "seed", data, store);
        memory.changed(store);
        for (const step of answered.later ?? []) {
            setTimeout(() => {
                step.make();
                memory.changed(store);
            }, step.after);
        }
        return answered;
    };
    /** What a visitor does: a click or a key first, then what it asks for. */
    const act = (command: string, data: Record<string, unknown>) => {
        memory.touch();
        return rpc(command, data);
    };
    const send = (block: string, message: string, id: string) => act("agentinput", { blockid: block, message, message_id: id });
    return { memory, store, restored, rpc, act, send };
}

const read = (store: DemoStore, block: string) =>
    (
        answerRpc("blockfile:read_range", "seed", { block_id: block, offset: 0, limit: 1_000 }, store).data as {
            lines: string[];
        }
    ).lines.map((line) => JSON.parse(line) as Line);
const said = (store: DemoStore, block: string, text: string) =>
    read(store, block).filter((line) => line.type === "user" && line.message?.content === text).length;
const state = (store: DemoStore, slug: string) => seedRuntime(store.story).find((row) => row.name === slug)?.state;
const run = (ms = MAX_TURN_MS + 1_000) => vi.advanceTimersByTimeAsync(ms);
const answer = { answers: { "Which payment provider should the tests stub?": "Stripe" } };

beforeEach(() => void vi.useFakeTimers({ now: new Date("2026-12-26T12:00:00Z") }));
afterEach(() => void vi.useRealTimers());

describe("the demo's memory", () => {
    it("saves nothing until the visitor does something", async () => {
        const storage = memoryStorage();
        const open = page(storage);
        open.rpc("setconfig", { "term:fontsize": 14 });
        await run();
        expect(open.restored).toBe(false);
        expect(storage.getItem(SAVE_KEY)).toBeNull();
    });

    it("brings a visitor's messages and new tabs back on the next load", async () => {
        const storage = memoryStorage();
        const first = page(storage);
        first.send(WEB, "add dark mode", "m1");
        first.act("pane.open", { view: "term", stack_onto_block_id: WEB });
        await run();
        const lines = read(first.store, WEB);
        const tabs = JSON.stringify(first.store.get("layout:demo-layout"));

        const next = page(storage);
        expect(next.restored).toBe(true);
        expect(read(next.store, WEB)).toEqual(lines);
        expect(JSON.stringify(next.store.get("layout:demo-layout"))).toBe(tabs);
        // A block made after the reload does not take the id of one made before it.
        const made = next.store.nextBlockId();
        expect(first.store.list().map((obj) => obj.oid)).not.toContain(made);
    });

    it("finishes a reply that was still playing, and what waited behind it", async () => {
        const storage = memoryStorage();
        const first = page(storage);
        first.send(WEB, "fix the header", "m1");
        first.send(WEB, "then the footer", "m2");
        await run(1_000);
        expect(state(first.store, "web-frontend")).toBe("working");

        const next = page(storage);
        expect(state(next.store, "web-frontend")).toBe("idle");
        expect(said(next.store, WEB, "fix the header")).toBe(1);
        expect(said(next.store, WEB, "then the footer")).toBe(1);
        expect(read(next.store, WEB).at(-1)?.type).toBe("result");
    });

    it("keeps a message that had not been picked up yet", async () => {
        const storage = memoryStorage();
        const first = page(storage);
        first.send(WEB, "quick one", "m1");
        // Saved before the agent's own moment to pick it up has come.
        first.memory.flush();
        expect(said(first.store, WEB, "quick one")).toBe(0);

        const next = page(storage);
        expect(said(next.store, WEB, "quick one")).toBe(1);
        expect(read(next.store, WEB).at(-1)?.type).toBe("result");
    });

    it("shows the same replies and cards on the next load as on the one that wrote them", async () => {
        const storage = memoryStorage();
        const first = page(storage);
        first.send(WEB, "fix the header", "m1");
        first.send(WEB, "then the footer", "m2");
        await run(1_000);
        const before = JSON.parse(storage.getItem(SAVE_KEY)!).at;
        const second = page(storage);
        const lines = read(second.store, WEB);
        const logs = JSON.stringify(second.store.logs);
        const cards = JSON.stringify(second.store.story);

        // Later, so anything written anew would differ. No timer runs: the first page is gone.
        vi.setSystemTime(Date.now() + 60_000);
        const third = page(storage);
        expect(read(third.store, WEB)).toEqual(lines);
        expect(JSON.stringify(third.store.logs)).toBe(logs);
        expect(JSON.stringify(third.store.story)).toBe(cards);
        // The visitor did nothing in between, so the save is no newer than it was.
        expect(JSON.parse(storage.getItem(SAVE_KEY)!).at).toBe(before);
    });

    it("keeps a message waiting behind the question, and answers it once after the answer", async () => {
        const storage = memoryStorage();
        const first = page(storage);
        first.send(CODEX, "also add a test", "m1");
        await run(1_000);

        const next = page(storage);
        expect(state(next.store, "totals-service")).toBe("waiting_on_user");
        expect(said(next.store, CODEX, "also add a test")).toBe(1);
        next.act("agentanswer", answer);
        await run(60_000);
        await run();
        expect(said(next.store, CODEX, "also add a test")).toBe(1);
        expect(state(next.store, "totals-service")).toBe("idle");
    });

    it("finishes the work that followed the answer", async () => {
        const storage = memoryStorage();
        const first = page(storage);
        first.act("agentanswer", answer);
        await run(3_000);
        expect(state(first.store, "totals-service")).toBe("working");

        const next = page(storage);
        expect(next.store.story.paymentProvider).toBe("Stripe");
        expect(next.store.story.phase).toBe(4);
        expect(state(next.store, "totals-service")).toBe("idle");
        const whole = read(next.store, CODEX).length;
        await run();
        expect(read(first.store, CODEX)).toHaveLength(whole);
    });

    it("is not overwritten by a page left open from before, unless the visitor acts there", async () => {
        const storage = memoryStorage();
        const stale = page(storage);
        stale.act("setconfig", { "term:fontsize": 11 });
        await run(1_000);
        const newer = page(storage);
        newer.send(WEB, "add dark mode", "m1");
        await run();

        stale.rpc("setconfig", { "term:fontsize": 12 });
        await run(1_000);
        expect(said(page(storage).store, WEB, "add dark mode")).toBe(1);

        stale.act("setconfig", { "term:fontsize": 13 });
        await run(1_000);
        expect(page(storage).store.settings["term:fontsize"]).toBe(13);
    });

    it("takes what the visitor just did over a page that is only still playing a reply", async () => {
        const storage = memoryStorage();
        const playing = page(storage);
        playing.send(WEB, "fix the header", "m1");
        await run(1_000);
        const used = page(storage);
        await run(10);
        used.send(WEB, "add dark mode", "m2");
        await run(50);
        // The other page writes again before this one has, with nothing new from the visitor there.
        playing.store.settings["term:fontsize"] = 12;
        playing.memory.changed(playing.store);
        playing.memory.flush();
        used.memory.flush();
        expect(said(page(storage).store, WEB, "add dark mode")).toBe(1);
    });

    it("starts fresh after a reset, which a page from before does not undo", async () => {
        const storage = memoryStorage();
        const old = page(storage);
        old.send(WEB, "add dark mode", "m1");
        await run();
        const other = page(storage);
        await run(10);
        other.memory.forget();

        old.rpc("setconfig", { "term:fontsize": 12 });
        await run(1_000);
        const next = page(storage);
        expect(next.restored).toBe(false);
        expect(said(next.store, WEB, "add dark mode")).toBe(0);
    });

    it("starts fresh when the demo itself has changed", async () => {
        const storage = memoryStorage();
        page(storage).send(WEB, "add dark mode", "m1");
        const first = page(storage);
        first.send(WEB, "add dark mode", "m1");
        await run();
        expect(createMemory(storage, "another-demo").load(createStore("seed"))).toBe(false);
    });

    it("names one demo the same on any day", () => {
        const today = demoVersion();
        vi.setSystemTime(new Date("2027-03-01T08:30:00Z"));
        expect(demoVersion()).toBe(today);
    });

    it("says once something is kept", async () => {
        const open = page(memoryStorage());
        const kept = vi.fn();
        open.memory.onKept(kept);
        expect(kept).not.toHaveBeenCalled();
        open.act("setconfig", { "term:fontsize": 14 });
        await run(1_000);
        expect(kept).toHaveBeenCalled();
    });

    it("stays out of automated runs and of a browser without storage", () => {
        const win = (search: string, storage: () => Storage) =>
            ({
                location: { search },
                get localStorage() {
                    return storage();
                },
                addEventListener: () => {},
                document: { addEventListener: () => {} },
            }) as unknown as Window;
        const blocked = () => {
            throw new Error("SecurityError");
        };
        expect(openMemory(win("?tour=1", memoryStorage))).toBeNull();
        expect(openMemory(win("?report=1", memoryStorage))).toBeNull();
        expect(openMemory(win("?mode=empty", memoryStorage))).toBeNull();
        expect(openMemory(win("", blocked))).toBeNull();
        expect(openMemory(win("", memoryStorage))).not.toBeNull();
    });
});

describe("the transport with a memory", () => {
    const realFetch = globalThis.fetch;
    const realSocket = globalThis.WebSocket;
    const realLog = console.log;
    const realError = console.error;
    afterEach(() => {
        globalThis.fetch = realFetch;
        globalThis.WebSocket = realSocket;
        console.log = realLog;
        console.error = realError;
    });

    it("saves what comes in over the socket", async () => {
        const storage = memoryStorage();
        const memory = createMemory(storage);
        installDemoTransport("seed", memory);
        const socket = new WebSocket("ws://demo.example/ws");
        memory.touch();
        const message = { command: "agentinput", data: { blockid: WEB, message: "over the wire", message_id: "w1" } };
        socket.send(JSON.stringify({ wscommand: "rpc", message }));
        await run();
        expect(storage.getItem(SAVE_KEY)).toContain("over the wire");
    });

    it("drops a save it cannot read and starts fresh", () => {
        const storage = memoryStorage();
        storage.setItem(SAVE_KEY, JSON.stringify({ version: demoVersion(), by: "x", at: 1, state: { objects: 5 } }));
        vi.spyOn(console, "warn").mockImplementation(() => {});
        installDemoTransport("seed", createMemory(storage));
        expect(JSON.parse(storage.getItem(SAVE_KEY)!).state).toBeNull();
    });
});
