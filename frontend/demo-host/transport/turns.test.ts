// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { acceptConnectivity, connectivity } from "@/app/store/connectivity";
import { holdsInput, serviceReachability } from "@/app/view/agent/offline/offline-input";
import { TranscriptCursor, type TranscriptFileEvent } from "@/app/view/agent/transcript-cursor";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { answerRpc, answerService, createStore, type DemoStore } from "./answer";
import { MAX_TURN_MS } from "./mock-work";
import { seedRuntime } from "./seed";

type Event = { event: string; scopes?: string[]; data: Record<string, unknown> & TranscriptFileEvent };
type Line = { type: string; content?: string; message?: { content: string } };

const WEB = "demo-agent-web-frontend";
const FOREMAN = "demo-agent-foreman";
const TESTER = "demo-agent-endpoint-tests";
const CODEX = "demo-agent-totals-service";

function page() {
    const store = createStore("seed");
    const events: Event[] = [];
    store.io.emit = (event) => events.push(event as Event);
    return { store, events };
}

const rpc = (store: DemoStore, command: string, data: Record<string, unknown>) => answerRpc(command, "seed", data, store);
const send = (store: DemoStore, block: string, message: string, id: string, extra: Record<string, unknown> = {}) =>
    rpc(store, "agentinput", { blockid: block, message, message_id: id, ...extra });
const read = (store: DemoStore, block: string) =>
    (rpc(store, "blockfile:read_range", { block_id: block, offset: 0, limit: 1_000 }).data as { lines: string[] }).lines.map((line) => JSON.parse(line) as Line);
// What the person said: a teammate's note is a user line too.
const said = (store: DemoStore, block: string) =>
    read(store, block)
        .filter((l) => l.type === "user" && !l.message!.content.startsWith("[JEKT:"))
        .map((l) => l.message!.content);
const results = (store: DemoStore, block: string) => read(store, block).filter((l) => l.type === "result").length;
const state = (store: DemoStore, slug: string) => seedRuntime(store.story).find((r) => r.name === slug)?.state;
const named = (events: Event[], name: string) => events.filter((e) => e.event === name).map((e) => e.data.message_id);
const run = (ms = MAX_TURN_MS + 1_000) => vi.advanceTimersByTimeAsync(ms);

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

describe("a message to an idle agent", () => {
    it("is accepted, answered and ended, the agent busy only meanwhile", async () => {
        const { store, events } = page();
        const before = results(store, WEB);
        expect(state(store, "web-frontend")).toBe("idle");
        send(store, WEB, "add dark mode", "m1");
        await run(500);
        expect(named(events, "agent-message-accepted")).toEqual(["m1"]);
        expect(state(store, "web-frontend")).toBe("working");
        await run();
        expect(state(store, "web-frontend")).toBe("idle");
        expect(said(store, WEB)).toContain("add dark mode");
        expect(results(store, WEB)).toBe(before + 1);
        expect(read(store, WEB).at(-1)?.type).toBe("result");
    });

    it("sends the open pane every line it stores, with no gap", async () => {
        const { store, events } = page();
        const before = read(store, WEB).length;
        const delivered: string[] = [];
        const cursor = new TranscriptCursor({
            deliver: (text) => delivered.push(text),
            echo: () => {},
            isOwnEcho: () => false,
            reset: () => {},
            readRange: () => Promise.reject(new Error("no gap expected")),
            log: () => {},
        });
        cursor.settle({ stream: `b:${WEB}`, gen: "demo-gen-1", next: before });
        send(store, WEB, "add dark mode", "m1");
        await run();
        for (const e of events.filter((e) => e.event === "blockfile" && e.scopes?.includes(`block:${WEB}`))) cursor.push(e.data);
        expect(delivered.join("").trim().split("\n")).toHaveLength(read(store, WEB).length - before);
    });

    it("answers each of the nine agents and leaves every one idle", async () => {
        const { store } = page();
        // The one with the open question answers after it.
        rpc(store, "agentcancel", { blockid: CODEX, tool_use_id: "demo-tool-ask" });
        const rows = seedRuntime(store.story);
        rows.forEach((row, at) => send(store, String(row.block_id), "hello", `m${at}`));
        await run();
        for (const row of rows) {
            expect(said(store, String(row.block_id)), String(row.name)).toContain("hello");
            expect(state(store, String(row.name)), String(row.name)).toBe("idle");
        }
    });

    it("starts no turn for AgentMux's own notes, a warm-up, an empty message or a repeat", async () => {
        const { store, events } = page();
        send(store, WEB, "", "a", { prestart: true });
        send(store, WEB, "a note", "b", { system: true });
        send(store, WEB, "   ", "c");
        await run();
        expect(events).toEqual([]);
        send(store, WEB, "hello", "d");
        await run();
        const ended = results(store, WEB);
        send(store, WEB, "hello", "d");
        await run();
        expect(results(store, WEB)).toBe(ended);
    });

    it("answers a message sent again without writing it twice", async () => {
        const { store } = page();
        send(store, WEB, "hello", "a");
        await run();
        send(store, WEB, "hello", "a", { resend: true });
        await run();
        expect(said(store, WEB).filter((t) => t === "hello")).toHaveLength(1);
    });

    it("shows in a second view of the same agent too", async () => {
        const { store, events } = page();
        // Every agent has a pane already, so a new agent pane is a second view of a teammate.
        const made = answerService({ service: "object", method: "CreateBlock", args: [{ meta: { view: "agent" } }] }, store, "seed");
        const second = made.body.data as string;
        const slug = (store.get(`block:${second}`)?.meta as { agentId: string }).agentId;
        send(store, second, "hello", "a");
        await run();
        const scopes = new Set(events.filter((e) => e.event === "blockfile").flatMap((e) => e.scopes ?? []));
        expect(scopes).toContain(`block:${second}`);
        expect(scopes).toContain(`block:demo-agent-${slug}`);
    });
});

describe("a message while the agent is working", () => {
    it("waits its turn, in order", async () => {
        const { store, events } = page();
        send(store, WEB, "first", "a");
        send(store, WEB, "second", "b");
        send(store, WEB, "third", "c");
        await run(1_000);
        expect(named(events, "agent-message-queued")).toEqual(["b", "c"]);
        expect(said(store, WEB)).not.toContain("second");
        await run(3 * MAX_TURN_MS);
        expect(named(events, "agent-message-accepted")).toEqual(["a", "b", "c"]);
        expect(said(store, WEB).slice(-3)).toEqual(["first", "second", "third"]);
        expect(state(store, "web-frontend")).toBe("idle");
    });

    it("can be taken back while it waits, not once it is being answered", async () => {
        const { store } = page();
        send(store, WEB, "first", "a");
        send(store, WEB, "second", "b");
        await run(1_000);
        expect(rpc(store, "agentwithdraw", { blockid: WEB, message_id: "a" }).data).toEqual({ withdrawn: false });
        expect(rpc(store, "agentwithdraw", { blockid: WEB, message_id: "b" }).data).toEqual({ withdrawn: true });
        await run();
        expect(said(store, WEB)).not.toContain("second");
    });

    it("is answered after Stop, which ends the running turn where it is", async () => {
        const { store, events } = page();
        send(store, WEB, "first", "a");
        send(store, WEB, "second", "b");
        await run(2_000);
        const ended = results(store, WEB);
        rpc(store, "controllerinput", { blockid: WEB, signame: "SIGINT" });
        expect(results(store, WEB)).toBe(ended + 1);
        const lines = read(store, WEB).length;
        await run();
        expect(named(events, "agent-message-accepted")).toEqual(["a", "b"]);
        expect(read(store, WEB)[lines]).toMatchObject({ type: "user", message: { content: "second" } });
    });

    it("is not answered once the agent is shut down", async () => {
        const { store } = page();
        send(store, WEB, "first", "a");
        send(store, WEB, "second", "b");
        await run(2_000);
        rpc(store, "agentshutdown", { blockid: WEB });
        const lines = read(store, WEB).length;
        await run();
        expect(read(store, WEB)).toHaveLength(lines);
        expect(state(store, "web-frontend")).toBe("stopped");
    });

    it("runs no turn for a message stopped before it was picked up", async () => {
        const { store } = page();
        const before = read(store, WEB).length;
        send(store, WEB, "first", "a");
        rpc(store, "agentstop", { blockid: WEB });
        await run();
        expect(read(store, WEB).slice(before).filter((l) => l.type === "tool_call")).toEqual([]);
        expect(state(store, "web-frontend")).toBe("idle");
    });
});

// Answers the question and lets the steps that follow play on the test's clock.
const choose = (store: DemoStore) => {
    const answered = rpc(store, "agentanswer", { blockid: CODEX, tool_use_id: "demo-tool-ask", answers: { q: "Stripe" } });
    for (const step of answered.later ?? []) {
        setTimeout(() => {
            for (const event of step.make()) store.io.emit(event);
        }, step.after);
    }
};
// Whether the last thing the pane's tab was told is that a turn is running.
const bar = (events: Event[], block: string) =>
    events.filter((e) => e.event === "controllerstatus" && e.scopes?.includes(`block:${block}`)).at(-1)?.data.turn_active;
const status = (store: DemoStore, block: string) =>
    (answerService({ service: "block", method: "GetControllerStatus", args: [block] }, store, "seed").body.data as { turn_active: boolean }).turn_active;

describe("the first tab", () => {
    it("loads idle with finished work, and takes a message at once", async () => {
        const { store, events } = page();
        expect(state(store, "foreman")).toBe("idle");
        expect(status(store, FOREMAN)).toBe(false);
        expect(read(store, FOREMAN).at(-1)?.type).toBe("result");
        expect(send(store, FOREMAN, "add dark mode", "a").notice).toBeUndefined();
        await run(500);
        expect(named(events, "agent-message-accepted")).toEqual(["a"]);
    });
});

describe("what a pane is told of the model API", () => {
    it("is that it can be reached, so nothing typed is held back", () => {
        const { store } = page();
        const status = rpc(store, "connectivity.status", {}).data;
        acceptConnectivity(status);
        expect(connectivity()).toEqual(status);
        expect(holdsInput(false, serviceReachability(connectivity()?.services, "model_api:anthropic"))).toBe(false);
    });
});

describe("the agent with the open question", () => {
    it("loads waiting on it, mid-turn, its tab in progress", () => {
        const { store } = page();
        expect(state(store, "totals-service")).toBe("waiting_on_user");
        expect(status(store, CODEX)).toBe(true);
        expect(read(store, CODEX).at(-1)).toMatchObject({ type: "tool_call", tool: "AskUserQuestion" });
        // The pane marking itself as waiting would turn the tab's moving bar into a still line.
        rpc(store, "setmeta", { oref: `block:${CODEX}`, meta: { "term:awaiting_user": true } });
        expect(store.get(`block:${CODEX}`)?.meta).not.toHaveProperty("term:awaiting_user");
    });

    it("holds a message until the question is answered and the work is done", async () => {
        const { store, events } = page();
        expect(send(store, CODEX, "and then?", "a").notice).toContain("totals-service is waiting for your answer");
        await run();
        expect(said(store, CODEX)).not.toContain("and then?");
        choose(store);
        expect(state(store, "totals-service")).toBe("working");
        await run();
        await run();
        expect(said(store, CODEX)).toContain("and then?");
        expect(state(store, "totals-service")).toBe("idle");
        expect(bar(events, CODEX)).toBe(false);
    });

    it("answers what waited once the question is closed unanswered", async () => {
        const { store, events } = page();
        send(store, CODEX, "never mind, hello", "a");
        rpc(store, "agentcancel", { blockid: CODEX, tool_use_id: "demo-tool-ask" });
        expect(bar(events, CODEX)).toBe(false);
        await run();
        expect(said(store, CODEX)).toContain("never mind, hello");
        expect(state(store, "totals-service")).toBe("idle");
    });

    it("drops the question on Stop, and is free for the next message", async () => {
        const { store, events } = page();
        rpc(store, "controllerinput", { blockid: CODEX, signame: "SIGINT" });
        expect(state(store, "totals-service")).toBe("idle");
        expect(bar(events, CODEX)).toBe(false);
        expect(read(store, CODEX).at(-1)?.type).toBe("result");
        send(store, CODEX, "hello", "a");
        await run(500);
        expect(named(events, "agent-message-accepted")).toEqual(["a"]);
    });

    it("writes nothing more once the work after the answer is stopped", async () => {
        const { store, events } = page();
        choose(store);
        await run(3_000);
        rpc(store, "controllerinput", { blockid: CODEX, signame: "SIGINT" });
        const lines = read(store, CODEX).length;
        await run();
        expect(read(store, CODEX)).toHaveLength(lines);
        expect(state(store, "totals-service")).toBe("idle");
        expect(bar(events, CODEX)).toBe(false);
    });

    it("ends its own turn before an answer given on the board starts the story", async () => {
        const { store } = page();
        rpc(store, "agentcancel", { blockid: CODEX, tool_use_id: "demo-tool-ask" });
        send(store, CODEX, "hello", "a");
        await run(2_000);
        expect(state(store, "totals-service")).toBe("working");
        const before = read(store, CODEX).length;
        rpc(store, "kanban.act", { action: "answer", id: "demo-task-5", text: "Stripe" });
        const after = read(store, CODEX).slice(before);
        expect(after[0].type).toBe("result");
        const length = read(store, CODEX).length;
        await run();
        expect(read(store, CODEX)).toHaveLength(length);
    });
});

describe("a pane tab's progress bar", () => {
    it("starts and stops with each turn, in every view of the agent", async () => {
        const { store, events } = page();
        send(store, WEB, "hello", "a");
        await run(500);
        expect(bar(events, WEB)).toBe(true);
        await run();
        expect(bar(events, WEB)).toBe(false);
    });
});

describe("the board", () => {
    it("gains the cards the Web crew files, a few at most", async () => {
        const { store } = page();
        const cards = () => (rpc(store, "kanban.list", {}).data as { tasks: Array<{ id: string; title: string; state: string }> }).tasks;
        for (let turn = 0; turn < 60; turn++) {
            send(store, WEB, "carry on", `m${turn}`);
            await run();
        }
        const filed = cards().filter((t) => t.id.startsWith("demo-task-filed-"));
        expect(filed.length).toBeGreaterThan(0);
        expect(filed.length).toBeLessThanOrEqual(4);
        expect(new Set(filed.map((t) => t.title)).size).toBe(filed.length);
        rpc(store, "kanban.act", { action: "start", id: filed[0].id, agent: "web-frontend" });
        expect(cards().find((t) => t.id === filed[0].id)?.state).toBe("claimed");
    });
});
