// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { DEMO_ALLOWED_VIEWS } from "../demo-views";
import appWidgets from "../../../crates/srv-core/src/config/widgets.json";
import { STEPS } from "../tour";
import { agentEntries } from "@/app/modals/palette-agent-entries";
import { RpcApi } from "@/app/store/rpc-api";
import { DroneRunsModel } from "@/app/view/drone/drone-runs-model";
import { TranscriptCursor, type TranscriptFileEvent } from "@/app/view/agent/transcript-cursor";
import type { RunsListResult } from "@/types/rpc/RunsListResult";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerRpc, answerService, answerTerminalInput, createStore, REPLY_DELAY_MS } from "./answer";
import { commandOp } from "./classify";
import { installDemoTransport } from "./fake-transport";
import { DEMO, seedRuntime } from "./seed";
import { runCommand } from "./shell";

const realFetch = globalThis.fetch;
const RealWS = globalThis.WebSocket;
const realLog = console.log;
const realError = console.error;

afterEach(() => {
    globalThis.fetch = realFetch;
    globalThis.WebSocket = RealWS;
    console.log = realLog;
    console.error = realError;
});

describe("command names", () => {
    it("reads a service by its method, and keeps HTTP off the RPC list", () => {
        expect(commandOp("service", "object.GetObject")).toBe("read");
        expect(commandOp("service", "object.CreateBlock")).toBe("write");
        expect(commandOp("rpc", "getfullconfig")).toBe("read");
        expect(commandOp("rpc", "operator.challenge")).toBe("read");
        expect(commandOp("ws", "blockinput")).toBe("write");
        expect(commandOp("http", "http /assets/app.js")).toBe("read");
    });
});

describe("the seeded answers", () => {
    it("leaves each agent's palette row to draw its provider's logo, never a blank icon", () => {
        const rows = seedRuntime() as unknown as Parameters<typeof agentEntries>[0];
        for (const entry of agentEntries(rows, new Map(), () => {})) {
            expect(entry.icon, entry.label).toBeUndefined();
            expect(entry.provider, entry.label).toBeTruthy();
        }
    });

    it("returns the client in seed mode and nothing in empty mode", () => {
        const seed = createStore("seed");
        const empty = createStore("empty");
        const seeded = answerService({ service: "client", method: "GetClientData", args: [] }, seed, "seed");
        const missing = answerService({ service: "client", method: "GetClientData", args: [] }, empty, "empty");
        expect(seeded.answer).toBe("seed");
        expect((seeded.body.data as { windowids: string[] }).windowids).toEqual(["demo-window"]);
        expect(missing.body.data).toBeNull();
        expect(missing.answer).toBe("empty");
    });

    it("mints a block id and echoes a missing object as not found", () => {
        const store = createStore("seed");
        const made = answerService({ service: "object", method: "CreateBlock", args: [{ meta: { view: "term" } }] }, store, "seed");
        expect(made.answer).toBe("shape");
        expect(made.body.data).toBe("block-made-1");
        expect((made.body.updates as { otype: string }[]).map((u) => u.otype)).toEqual(["block", "tab"]);
        const again = answerService({ service: "object", method: "CreateBlock", args: [{}] }, store, "seed");
        expect(again.body.data).toBe("block-made-2");
        const miss = answerService({ service: "object", method: "GetObject", args: ["block:nope"] }, store, "seed");
        expect(miss.body.error).toBe("not found: block:nope");
        expect(miss.answer).toBe("empty");
    });

    it("keeps meta writes in the object copy for UpdateObjectMeta and setmeta", () => {
        const store = createStore("seed");
        const meta = answerService(
            {
                service: "object",
                method: "UpdateObjectMeta",
                args: ["block:demo-agent-web-frontend", { "term:live_phrase": "A new invented line" }],
            },
            store,
            "seed"
        );
        expect(meta.answer).toBe("copy");
        expect((store.get("block:demo-agent-web-frontend")?.meta as Record<string, unknown>)["term:live_phrase"]).toBe("A new invented line");
        const rpc = answerRpc("setmeta", "seed", { oref: "block:demo-agent-web-frontend", meta: { "term:live_phrase": "Changed again" } }, store);
        expect(rpc.answer).toBe("copy");
        expect((store.get("block:demo-agent-web-frontend")?.meta as Record<string, unknown>)["term:live_phrase"]).toBe("Changed again");
    });

    it("answers the tests agent's question once, moving its card, and keeps a dragged card where it was dropped", () => {
        const store = createStore("seed");
        const initial = answerRpc("kanban.list", "seed", undefined, store).data as {
            tasks: Array<{ id: string; state: string; card: { question: string; note: string } }>;
        };
        expect(initial.tasks.find((t) => t.id === "demo-task-5")?.state).toBe("blocked");
        expect(initial.tasks.find((t) => t.id === "demo-task-5")?.card.question).toContain("payment provider");

        const answer = answerRpc(
            "agentanswer",
            "seed",
            {
                blockid: "demo-agent-totals-service",
                tool_use_id: "demo-tool-ask",
                answers: { "Which payment provider should the tests stub?": "Stripe" },
            },
            store
        );
        expect(answer.answer).toBe("copy");
        expect(store.story.paymentProvider).toBe("Stripe");
        const afterAnswer = answerRpc("kanban.list", "seed", undefined, store).data as {
            tasks: Array<{ id: string; state: string; card: { question: string; note: string } }>;
            now: number;
        };
        const testsCard = afterAnswer.tasks.find((t) => t.id === "demo-task-5")!;
        expect(testsCard.state).toBe("claimed");
        expect(testsCard.card.question).toBe("");
        expect(testsCard.card.note).toContain("Stripe");
        const lines = answerRpc("blockfile:read_range", "seed", { block_id: "demo-agent-totals-service", offset: 0, limit: 20 }, store).data as { lines: string[] };
        expect(lines.lines.join("\n")).toContain("Using Stripe as the test stub");

        // A waiting card dropped on another agent's group stays there; dropped on an agent's name, it starts.
        const card = (id: string) =>
            (answerRpc("kanban.list", "seed", undefined, store).data as { tasks: Array<{ id: string; state: string; target_agent: string; card: { rank: number } }> }).tasks.find((t) => t.id === id)!;
        answerRpc("kanban.act", "seed", { action: "move", id: "demo-task-1", agent: "web-frontend", rank: 7 }, store);
        expect(card("demo-task-1")).toMatchObject({ state: "open", target_agent: "web-frontend", card: { rank: 7 } });
        answerRpc("kanban.act", "seed", { action: "start", id: "demo-task-1", agent: "delivery-lead" }, store);
        expect(card("demo-task-1")).toMatchObject({ state: "claimed", target_agent: "delivery-lead" });
        expect(answerRpc("kanban.act", "seed", { action: "start", id: "demo-task-1", agent: "nobody" }, store).notice).toMatch(/Changes are off/);
        const moved = answerRpc("kanban.act", "seed", { action: "move", id: "demo-task-2", agent: "web-frontend" }, store);
        expect(moved.answer).toBe("copy");
        const afterMove = answerRpc("kanban.list", "seed", undefined, store).data as {
            tasks: Array<{ id: string; state: string }>;
        };
        expect(afterMove.tasks.find((t) => t.id === "demo-task-2")?.state).toBe("claimed");
        const typed = answerRpc("agentinput", "seed", { blockid: "demo-agent-endpoint-tests", message: "secret typed text" }, store);
        expect(typed.notice).toBeUndefined();
        // A pane with no agent of the demo's still says where the words went: nowhere.
        const elsewhere = answerRpc("agentinput", "seed", { blockid: "block-kanban", message: "secret typed text" }, store);
        expect(elsewhere.notice).toBe("This is a demo — nothing you type leaves the page.");
        expect(JSON.stringify(store.story)).not.toContain("secret typed text");
    });

    it("gives a left-out view the plain Not in the demo card and keeps the offered views", () => {
        const store = createStore("seed");
        const leftOut = answerService({ service: "object", method: "CreateBlock", args: [{ meta: { view: "vault" } }] }, store, "seed");
        expect(leftOut.answer).toBe("shape");
        const oid = leftOut.body.data as string;
        const made = store.get(`block:${oid}`);
        expect(made?.meta).toEqual({ view: "demo-unavailable", "demo-unavailable:view": "vault" });
        const allowed = answerService({ service: "object", method: "CreateBlock", args: [{ meta: { view: "swarm" } }] }, store, "seed");
        expect((store.get(`block:${allowed.body.data as string}`)?.meta as { view?: string }).view).toBe("swarm");
        const noView = answerService({ service: "object", method: "CreateBlock", args: [{ meta: {} }] }, store, "seed");
        expect((store.get(`block:${noView.body.data as string}`)?.meta as { view?: string }).view).toBeUndefined();
    });

    it("applies layout intents to the in-memory layout copy so opened panes stay in the tree", () => {
        const store = createStore("seed");
        const inserted = answerRpc(
            "layout.applyIntent",
            "seed",
            { tab_id: "demo-tab", action_id: "act-1", intent: { type: "insert", node: { id: "n-agent", data: { blockId: "demo-agent-endpoint-tests" } }, focused: true }, focused_node_id: "n-agent", magnified_node_id: "" },
            store
        ).data as { applied: boolean; version: number };
        expect(inserted.applied).toBe(true);
        const layout = store.get("layout:demo-layout") as { version: number; focusednodeid: string; rootnode: { children: Array<{ id: string }> } };
        expect(layout.focusednodeid).toBe("n-agent");
        expect(layout.rootnode.children.map((c) => c.id)).toContain("n-agent");
        const deleted = answerRpc(
            "layout.applyIntent",
            "seed",
            { tab_id: "demo-tab", action_id: "act-2", intent: { type: "delete", nodeId: "n-agent" }, focused_node_id: "", magnified_node_id: "" },
            store
        ).data as { applied: boolean; version: number };
        expect(deleted.applied).toBe(true);
        expect(deleted.version).toBeGreaterThan(inserted.version);
        expect((store.get("layout:demo-layout")?.rootnode as { children: Array<{ id: string }> }).children.map((c) => c.id)).not.toContain("n-agent");
        answerRpc(
            "layout.applyIntent",
            "seed",
            { tab_id: "demo-tab", action_id: "act-3", intent: { type: "view" }, focused_node_id: "demo-welcome", magnified_node_id: "n-agent" },
            store
        );
        expect(store.get("layout:demo-layout")?.magnifiednodeid).toBe("n-agent");
        answerRpc(
            "layout.applyIntent",
            "seed",
            { tab_id: "demo-tab", action_id: "act-4", intent: { type: "view" }, focused_node_id: "demo-welcome", magnified_node_id: "" },
            store
        );
        expect(store.get("layout:demo-layout")?.magnifiednodeid).toBe("");
        const edgeStore = createStore("seed");
        answerRpc("layout.applyIntent", "seed", { tab_id: "demo-tab", action_id: "e-1", intent: { type: "insert", node: { id: "n-card", data: { blockId: "demo-welcome" } } }, focused_node_id: "n-card", magnified_node_id: "" }, edgeStore);
        const edged = answerRpc("layout.applyIntent", "seed", { tab_id: "demo-tab", action_id: "e-2", intent: { type: "movetoedge", nodeId: "n-card", edge: "left" }, focused_node_id: "n-card", magnified_node_id: "" }, edgeStore).data as { applied: boolean };
        expect(edged.applied).toBe(true);
        const edgeRoot = edgeStore.get("layout:demo-layout")?.rootnode as { children: Array<{ id: string; children?: unknown[] }> };
        expect(edgeRoot.children[0].id).toBe("n-card");
        expect(edgeRoot.children[1].children?.length ?? 0).toBeGreaterThan(0);
        answerRpc("layout.applyIntent", "seed", { tab_id: "demo-tab", action_id: "e-3", intent: { type: "clear" }, focused_node_id: "demo-welcome", magnified_node_id: "" }, edgeStore);
        answerRpc("layout.applyIntent", "seed", { tab_id: "demo-tab", action_id: "e-4", intent: { type: "insert", node: { id: "n-first", data: { blockId: "demo-welcome" } } }, focused_node_id: "n-first", magnified_node_id: "" }, edgeStore);
        answerRpc("layout.applyIntent", "seed", { tab_id: "demo-tab", action_id: "e-5", intent: { type: "insert", node: { id: "n-second", data: { blockId: "demo-welcome" } } }, focused_node_id: "n-second", magnified_node_id: "" }, edgeStore);
        const grown = edgeStore.get("layout:demo-layout")?.rootnode as { children: Array<{ id: string }> };
        expect(grown.children.map((c) => c.id)).toEqual(["n-first", "n-second"]);
    });

    it("shows the pending question only in the second tab's transcript", () => {
        const store = createStore("seed");
        const read = (block: string) =>
            (answerRpc("blockfile:read_range", "seed", { block_id: block, offset: 0, limit: 50 }, store).data as { lines: string[] }).lines.join("\n");
        const asking = seedRuntime().filter((row) => read(String(row.block_id)).includes("AskUserQuestion"));
        expect(asking.map((row) => row.name)).toEqual(["totals-service"]);
        const front = store.get("layout:demo-layout")?.rootnode as { children: Array<{ data: { blockStack?: string[]; activeBlockId?: string } }> };
        expect(front.children[0].data.blockStack?.[1]).toBe("demo-agent-totals-service");
        expect(front.children[0].data.activeBlockId).toBe("demo-agent-foreman");
    });

    it("seats the crew under one foreman, and the work goes down the chain", () => {
        const store = createStore("seed");
        const seat = (slug: string) => (store.get(`block:demo-agent-${slug}`)?.meta as Record<string, unknown>)["agent:seat"] as { role: string; lead: { id: string } | null };
        expect([seat("foreman").role, seat("foreman").lead]).toEqual(["foreman", null]);
        expect([seat("delivery-lead").role, seat("delivery-lead").lead?.id]).toEqual(["leader", "foreman"]);
        const crew = ["web-frontend", "totals-service", "endpoint-tests"];
        expect(crew.map((slug) => seat(slug).role)).toEqual(["worker", "worker", "platform_tester"]);
        expect(crew.map((slug) => seat(slug).lead?.id)).toEqual(crew.map(() => "delivery-lead"));
        const said = (slug: string) => (answerRpc("blockfile:read_range", "seed", { block_id: `demo-agent-${slug}`, offset: 0, limit: 50 }, store).data as { lines: string[] }).lines.join("\n");
        expect(said("delivery-lead")).toContain("FROM=foreman TO=delivery-lead");
        for (const slug of crew) expect(said(slug)).toContain(`FROM=delivery-lead TO=${slug}`);
    });

    it("does not pick a payment provider from unmatched Kanban answer text", () => {
        const store = createStore("seed");
        const bad = answerRpc("kanban.act", "seed", { action: "answer", id: "demo-task-5", text: "something else" }, store);
        expect(bad.data).toMatchObject({ ok: false });
        expect(bad.notice).toBe("Changes are off in the demo.");
        expect(store.story.paymentProvider).toBeNull();
    });

    it("names every widget and tour step as the app does", () => {
        const config = answerRpc("getfullconfig", "seed");
        const widgets = (config.data as { widgets: Record<string, { label: string; icon: string }> }).widgets;
        const app = appWidgets as Record<string, { label: string; icon: string }>;
        for (const [id, widget] of Object.entries(widgets)) {
            expect({ id, label: widget.label, icon: widget.icon }).toEqual({ id, label: app[id].label, icon: app[id].icon });
        }
        const names = Object.values(app).map((widget) => widget.label);
        for (const step of STEPS) expect(names, step.phase).toContain(step.label);
    });

    it("answers the operator challenge and the two widgets the tour clicks", () => {
        expect(answerRpc("operator.challenge", "empty")).toEqual({ data: { nonce: "demo-nonce" }, answer: "shape" });
        const config = answerRpc("getfullconfig", "seed");
        expect(config.answer).toBe("shape");
        const widgets = (config.data as { widgets: Record<string, { blockdef: { meta: { view: string } } }> }).widgets;
        // A widget for every view the demo offers, so the bar and the "+" menu list them all.
        expect(Object.values(widgets).map((w) => w.blockdef.meta.view).sort()).toEqual([...DEMO_ALLOWED_VIEWS].sort());
        // The question waits for the visitor, and no first-run card covers the board.
        expect((config.data as { settings: Record<string, unknown> }).settings).toMatchObject({ "factory:offer": "chosen", "agent:askquestiontimeoutms": 2_000_000_000, "notify:sound:agent.waiting.for.input": false });
        expect(answerRpc("getfullconfig", "empty").data).toBeNull();
    });

    it("tells the acme-web cart-total story with role names and demo.example PR numbers from 100 up", () => {
        const board = answerRpc("kanban.list", "seed").data as {
            tasks: Array<{ title: string; card: { pr_url: string; question: string } }>;
            agents: Array<{ name: string }>;
        };
        expect(board.agents.map((a) => a.name)).toEqual(["foreman", "totals-service", "web-frontend", "endpoint-tests", "delivery-lead"]);
        expect(board.tasks.some((t) => t.title.includes("Cart total in the header"))).toBe(true);
        expect(board.tasks.filter((t) => t.card.pr_url)).toHaveLength(3);
        for (const task of board.tasks.filter((t) => t.card.pr_url)) {
            const match = /^https:\/\/demo\.example\/acme-web\/pull\/(\d+)$/.exec(task.card.pr_url);
            expect(match, task.card.pr_url).not.toBeNull();
            expect(Number(match![1])).toBeGreaterThanOrEqual(100);
        }
        const blocked = board.tasks.find((t) => t.card.question);
        expect(blocked?.card.question).toContain("payment provider");
        const file = answerRpc("readeditorfile", "seed", { path: "/acme-web/src/components/Header.tsx" }).data as { content: string };
        expect(file.content).toContain("cart-total");
        expect(file.content).toContain("total.toFixed(2)");
    });

    it("seeds Fleet, Kanban, one agent's transcript, and a read-only editor file", () => {
        const tracked = answerRpc("agent.tracked-blocks", "seed");
        expect(tracked.answer).toBe("seed");
        expect((tracked.data as { block_ids: string[] }).block_ids).toHaveLength(9);

        const board = answerRpc("kanban.list", "seed").data as {
            tasks: Array<{ state: string; question?: string; card: { question: string } }>;
            agents: unknown[];
        };
        expect(board.tasks).toHaveLength(8);
        expect(board.agents).toHaveLength(5);
        expect(board.tasks.filter((t) => t.state === "blocked" && t.card.question)).toHaveLength(1);

        const store = createStore("seed");
        const made = answerService({ service: "object", method: "CreateBlock", args: [{ meta: { view: "agent" } }] }, store, "seed");
        // Every agent already has a pane tab, so a new agent pane is a second view of a teammate, never an empty picker.
        expect(made.answer).toBe("seed");
        expect((made.body.updates?.[0] as { obj: { oid: string; meta: { agentName: string } } }).obj).toMatchObject({ oid: "block-made-1", meta: { agentName: "web-frontend" } });
        const seededBlock = answerService({ service: "object", method: "GetObject", args: ["block:demo-agent-endpoint-tests"] }, store, "seed");
        expect(seededBlock.answer).toBe("seed");

        const count = answerRpc("blockfile:line_count", "seed", { block_id: "b", filename: "output" });
        expect(count.answer).toBe("seed");
        expect((count.data as { count: number }).count).toBeGreaterThan(1);
        const range = answerRpc("blockfile:read_range", "seed", { block_id: "b", filename: "output", offset: 0, limit: 2 });
        expect((range.data as { lines: string[] }).lines).toHaveLength(2);

        const probe = answerRpc("fileprobe", "seed", { path: "/acme-web/src/components/Header.tsx" });
        expect(probe.answer).toBe("seed");
        expect((probe.data as { read_only: boolean; kind: string }).read_only).toBe(false);
        expect((probe.data as { kind: string }).kind).toBe("text");
        const file = answerRpc("readeditorfile", "seed", { path: "/acme-web/src/components/Header.tsx" });
        expect(file.answer).toBe("seed");
        expect((file.data as { read_only: boolean }).read_only).toBe(false);

        // Only the Codex agent, waiting on its question, is mid-turn when the page opens.
        const status = (block: string) => answerService({ service: "block", method: "GetControllerStatus", args: [block] }, store, "seed");
        expect(status("demo-agent-totals-service").answer).toBe("seed");
        expect((status("demo-agent-totals-service").body.data as { turn_active: boolean }).turn_active).toBe(true);
        expect((status("demo-agent-endpoint-tests").body.data as { turn_active: boolean }).turn_active).toBe(false);
    });
});

describe("the fake transport", () => {
    it("logs a service read, a socket command, and a stray fetch under its own kind", async () => {
        const log = installDemoTransport("seed");
        const res = await fetch("http://demo.local/agentmux/service?service=object&method=GetObject", {
            method: "POST",
            body: JSON.stringify({ service: "object", method: "GetObject", args: ["client:demo-client"] }),
        });
        expect((await res.json()).data.oid).toBe("demo-client");

        await fetch("http://demo.local/assets/app.js");

        const messages: { data?: { resid?: string; data?: { nonce?: string } } }[] = [];
        const ws = new WebSocket("ws://demo.local/ws");
        ws.onmessage = (event) => messages.push(JSON.parse(String(event.data)));
        await Promise.resolve();
        ws.send(JSON.stringify({ wscommand: "rpc", message: { command: "operator.challenge", reqid: "r1" } }));
        ws.send(JSON.stringify({ wscommand: "blockinput", blockid: "b" }));
        await Promise.resolve();

        const report = log.report();
        expect(report.commands.find((row) => row.name === "object.GetObject")?.op).toBe("read");
        expect(report.commands.some((row) => row.kind === "http" && row.name === "http /assets/app.js")).toBe(true);
        expect(report.commands.some((row) => row.kind === "rpc" && row.name.startsWith("http"))).toBe(false);
        expect(report.commands.find((row) => row.name === "operator.challenge")?.kind).toBe("rpc");
        expect(report.commands.find((row) => row.name === "blockinput")?.kind).toBe("ws");
        const reply = messages.find((m) => m.data?.resid === "r1");
        expect(reply).toBeDefined();
        expect(reply?.data?.data?.nonce).toBe("demo-nonce");
        expect(report.distinct).toBe(3);
        expect(report.http).toBe(1);
    });

    it("marks a console error that names the command", () => {
        const log = installDemoTransport("empty");
        log.note("service", "client.GetClientData", "empty");
        console.error("call client.GetClientData error: boom");
        expect(log.calls.at(-1)?.broke).toBe(true);
        expect(log.report().commands[0]?.broke).toBe(true);
    });
});

describe("what the open panes are told", () => {
    const tests = "demo-agent-totals-service";
    const answer = (store: ReturnType<typeof createStore>, provider: string) =>
        answerRpc("agentanswer", "seed", { blockid: tests, tool_use_id: "demo-tool-ask", answers: { q: provider } }, store);
    const read = (store: ReturnType<typeof createStore>) =>
        (answerRpc("blockfile:read_range", "seed", { block_id: tests, offset: 0, limit: 50 }, store).data as { lines: string[] }).lines;

    it("appends the agent's reply to the live transcript, once", () => {
        const store = createStore("seed");
        const before = read(store).length;
        const [event] = answer(store, "PayPal").events as Array<{ event: string; scopes: string[]; data: TranscriptFileEvent }>;
        expect(event.event).toBe("blockfile");
        expect(event.scopes).toEqual([`block:${tests}`]);

        const delivered: string[] = [];
        const cursor = new TranscriptCursor({
            deliver: (text) => delivered.push(text),
            echo: () => {},
            isOwnEcho: () => false,
            reset: () => {},
            readRange: () => Promise.reject(new Error("no gap expected")),
            log: () => {},
        });
        cursor.settle({ stream: `b:${tests}`, gen: "demo-gen-1", next: before });
        cursor.push(event.data);
        expect(delivered.join("")).toContain("Using PayPal as the test stub");
        expect(delivered.join("").trim().split("\n")).toHaveLength(read(store).length - before);
        expect(answer(store, "Stripe").events).toBeUndefined();
    });

    it("carries on after the answer until the card is in review, with its history", () => {
        const store = createStore("seed");
        const before = read(store).length;
        const { later } = answer(store, "Stripe");
        const events = later!.flatMap((step) => step.make()) as Array<{ event: string; data: { data64?: string } }>;
        const said = events.filter((e) => e.event === "blockfile").map((e) => atob(e.data.data64!)).join("");
        expect(said).toContain("npm test -- cart");
        expect(said).toContain("Pull request #143");
        expect(JSON.parse(said.trim().split("\n").at(-1)!)).toMatchObject({ type: "result" });
        expect(read(store).length).toBeGreaterThanOrEqual(before + 6);
        expect(events.map((e) => e.event)).toContain("workqueue:changed");
        const card = (answerRpc("kanban.list", "seed", undefined, store).data as { tasks: Array<{ id: string; card: { pr_url: string } }> }).tasks.find((t) => t.id === "demo-task-5")!;
        expect(card.card.pr_url).toBe("https://demo.example/acme-web/pull/143");
        const detail = answerRpc("kanban.task", "seed", { id: "demo-task-5" }, store).data as { events: Array<{ kind: string }> };
        expect(detail.events.map((e) => e.kind)).toEqual(["created", "claimed", "asked", "answered", "submitted"]);
    });
    it("lists every agent, only the Codex one busy: waiting, then working, then done", async () => {
        const store = createStore("seed");
        const rows = () => answerRpc("agentruntime.list", "seed", {}, store).data as Array<{ name: string; state: string; block_id: string }>;
        const busy = () => rows().filter((r) => r.state !== "idle").map((r) => [r.name, r.state]);
        expect(rows()).toHaveLength(9);
        expect(busy()).toEqual([["totals-service", "waiting_on_user"]]);
        const { later } = answer(store, "Stripe");
        expect(busy()).toEqual([["totals-service", "working"]]);
        later!.forEach((step) => step.make());
        // The turn ends once the last step's events are out.
        await new Promise((done) => setTimeout(done, 1));
        expect(busy()).toEqual([]);
    });
    it("counts the seeded tasks under each stage", () => {
        const store = createStore("seed");
        const counts = answerRpc("kanban.stage-counts", "seed", undefined, store).data as { stages: Array<{ stage: string; count: number }> };
        expect(counts.stages.map((s) => s.stage)).toEqual(["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"]);
        expect(counts.stages.find((s) => s.stage === "needs")?.count).toBe(1);
    });

    it("splits beside the target when its parent already runs that way", () => {
        const store = createStore("seed");
        const intent = (actionId: string, body: Record<string, unknown>) =>
            answerRpc("layout.applyIntent", "seed", { tab_id: "demo-tab", action_id: actionId, intent: body }, store);
        const leaf = (id: string) => ({ id, flexDirection: "column", size: 1, data: { blockId: "demo-welcome" } });
        intent("s-0", { type: "clear" });
        intent("s-1", { type: "insert", node: leaf("n-a") });
        intent("s-2", { type: "insert", node: leaf("n-b") });
        intent("s-3", { type: "splithorizontal", targetNodeId: "n-a", newNode: leaf("n-c"), position: "after" });
        intent("s-4", { type: "splitvertical", targetNodeId: "n-b", newNode: leaf("n-d"), position: "before" });
        const root = store.get("layout:demo-layout")?.rootnode as { flexDirection: string; children: Array<{ id: string; flexDirection: string; children?: Array<{ id: string }> }> };
        expect(root.flexDirection).toBe("row");
        expect(root.children.map((c) => c.id)).toEqual(["n-a", "n-c", "demo-branch-s-4"]);
        expect(root.children[2].flexDirection).toBe("column");
        expect(root.children[2].children?.map((c) => c.id)).toEqual(["n-d", "n-b"]);
    });

    it("says its version as soon as the socket opens, then replies after an answer", async () => {
        vi.useFakeTimers();
        try {
            installDemoTransport("seed");
            const socket = new WebSocket("ws://demo.example/ws");
            const frames: Array<{ data: { command?: string; resid?: string; data?: { event?: string; scopes?: string[] } } }> = [];
            socket.onmessage = (event) => frames.push(JSON.parse(String(event.data)));
            await vi.advanceTimersByTimeAsync(0);
            expect(frames[0].data.data?.event).toBe("srvinfo");
            socket.send(JSON.stringify({ wscommand: "rpc", message: { command: "agentanswer", reqid: "r1", data: { answers: { q: "Stripe" } } } }));
            await vi.advanceTimersByTimeAsync(1000);
            // The agent is told it is still in a turn at once; its reply and the board follow the answer.
            expect(frames.map((f) => f.data.resid ?? f.data.data?.event)).toEqual(["srvinfo", "controllerstatus", "agentruntime:changed:demo-uid-totals-service", "workqueue:changed", "r1", "blockfile", "workqueue:changed"]);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("window tabs", () => {
    const call = (store: ReturnType<typeof createStore>, service: string, method: string, ...args: unknown[]) =>
        answerService({ service, method, args }, store, "seed").body;
    const workspace = (store: ReturnType<typeof createStore>) => store.get("workspace:demo-ws") as Record<string, any>;

    it("makes a tab with its own layout, switches to it and closes it again", () => {
        const store = createStore("seed");
        const first = workspace(store).activetabid as string;
        const made = call(store, "workspace", "CreateTab", "demo-ws", "", false, false);
        const id = made.data as string;
        const seeded = ["demo-tab", "demo-tab-product", "demo-tab-platform"];
        expect(workspace(store).tabids).toEqual([...seeded, id]);
        expect(workspace(store).activetabid).toBe(first);
        const tab = store.get(`tab:${id}`) as Record<string, any>;
        expect(tab.name).toBe("Tab 4");
        expect(store.get(`layout:${tab.layoutstate}`)).toBeDefined();
        expect((made.updates as { otype: string }[]).map((u) => u.otype)).toEqual(["layout", "tab", "workspace"]);

        call(store, "workspace", "SetActiveTab", "demo-ws", id);
        expect(workspace(store).activetabid).toBe(id);
        const pane = call(store, "object", "CreateBlock", { meta: { view: "term" } }, {}, id);
        expect((store.get(`tab:${id}`) as Record<string, any>).blockids).toEqual([pane.data]);
        call(store, "object", "DeleteBlock", pane.data);
        expect((store.get(`tab:${id}`) as Record<string, any>).blockids).toEqual([]);

        expect(call(store, "workspace", "CloseTab", "demo-ws", id).data).toEqual({ newactivetabid: "demo-tab-platform" });
        expect(workspace(store).tabids).toEqual(seeded);
    });

    it("keeps the only tab, and reorders and renames tabs", () => {
        const store = createStore("seed");
        const first = workspace(store).activetabid as string;
        call(store, "workspace", "CloseTab", "demo-ws", "demo-tab-product");
        call(store, "workspace", "CloseTab", "demo-ws", "demo-tab-platform");
        expect(call(store, "workspace", "CloseTab", "demo-ws", first).error).toBeTruthy();
        const id = call(store, "workspace", "CreateTab", "demo-ws", "", true, false).data as string;
        call(store, "workspace", "ReorderTab", "demo-ws", id, 0);
        expect(workspace(store).tabids).toEqual([id, first]);
        const before = (store.get(`tab:${id}`) as Record<string, any>).version;
        call(store, "object", "UpdateTabName", id, "Notes");
        expect(store.get(`tab:${id}`)).toMatchObject({ name: "Notes", version: before + 1 });
    });
});

it("runs the same pretend shell in a block inside an agent pane", () => {
    const store = createStore("seed");
    const made = answerRpc("createsubblock", "seed", { parentblockid: "p", blockdef: { meta: { view: "term", controller: "shell" } } }, store);
    const blockid = String(made.data).replace(/^block:/, "");
    expect(store.get(`block:${blockid}`)?.parentoref).toBe("block:p");
    expect(answerRpc("controllerresync", "seed", { blockid }, store).events).toHaveLength(1);
    expect(answerTerminalInput(store, blockid, btoa("pwd\r"))).toHaveLength(1);
    answerRpc("deletesubblock", "seed", { blockid }, store);
    expect(answerTerminalInput(store, blockid, btoa("pwd\r"))).toHaveLength(0);
});

it("tells the app about a pane setting it saved, with a higher version", () => {
    const store = createStore("seed");
    const before = Number(store.get("block:block-kanban")?.version);
    const reply = answerRpc("setmeta", "seed", { oref: "block:block-kanban", meta: { "demo:pick": "x" } }, store);
    expect(reply.events).toMatchObject([{ event: "waveobj:update", data: { oid: "block-kanban", obj: { version: before + 1 } } }]);
});

it("gives the Memory pages the empty lists they read", () => {
    const store = createStore("seed");
    const read = (command: string) => answerRpc(command, "seed", {}, store).data;
    expect(read("globalmemory:import_sources")).toMatchObject({ sources: [] });
    expect(read("agent:memory:dreams_list")).toMatchObject({ dreams: [] });
    expect(read("agent:memory:pollination")).toEqual({ answer: {} });
});

it("gives Drone's Runs tab an empty history in the shape it reads", async () => {
    const store = createStore("seed");
    const read = (command: string) => answerRpc(command, "seed", {}, store).data;
    // The pane's own model, answered by the demo: a reply in the wrong shape leaves it with an error to show.
    const call = vi.spyOn(RpcApi, "RunsListCommand").mockImplementation(async () => read("runs.list") as RunsListResult);
    const model = new DroneRunsModel();
    await model.refresh();
    call.mockRestore();
    expect(model.error()).toBeNull();
    expect(model.runs()).toEqual([]);
    expect(model.nowMs()).toBeGreaterThan(0);
    expect(read("jobs.reporters.list")).toMatchObject({ reporters: [] });
    expect(read("jobs.templates.list")).toMatchObject({ templates: [] });
});

describe("pane tabs", () => {
    type Node = { data?: { blockId?: string; blockStack?: string[] }; children?: Node[] };
    const leaves = (node: Node): Node["data"][] => (node.children ? node.children.flatMap(leaves) : [node.data]);
    const panes = (store: ReturnType<typeof createStore>, layout = "demo-layout") =>
        leaves(store.get(`layout:${layout}`)!.rootnode as Node);
    const open = (store: ReturnType<typeof createStore>, anchor: string, view: string) =>
        (answerRpc("pane.open", "seed", { view, meta: { view }, stack_onto_block_id: anchor }, store).data as { block_id: string }).block_id;

    it("adds the + tab to its pane, then switches and closes it", () => {
        const store = createStore("seed");
        const anchor = panes(store)[1]!.blockId!;
        const added = open(store, anchor, "term");
        expect(store.get(`block:${added}`)?.meta).toEqual({ view: "term" });
        expect(panes(store)[1]).toEqual({ blockId: added, blockStack: [anchor, added], activeBlockId: added });
        answerRpc("pane.activateTab", "seed", { block_id: anchor }, store);
        expect(panes(store)[1]?.blockId).toBe(anchor);
        answerRpc("pane.removeTab", "seed", { block_id: added }, store);
        expect(panes(store)[1]).toEqual({ blockId: anchor, blockStack: [anchor], activeBlockId: anchor });
    });

    it("moves a dragged tab to another pane", () => {
        const store = createStore("seed");
        const [left, right] = panes(store).map((pane) => pane!.blockId!);
        const team = panes(store)[0]!.blockStack!;
        const added = open(store, right, "help");
        answerRpc("pane.moveTab", "seed", { block_id: added, target_block_id: left, position: "before", activate: true }, store);
        expect(panes(store).map((pane) => pane?.blockStack)).toEqual([[added, ...team], [right]]);
        answerRpc("pane.moveTabs", "seed", { block_ids: [right], target_block_id: left }, store);
        expect(panes(store).map((pane) => pane?.blockStack)).toEqual([[added, ...team, right]]);
    });

    it("keeps a new window tab's panes out of the first tab's layout", () => {
        const store = createStore("seed");
        const before = JSON.stringify(panes(store));
        const id = answerService({ service: "workspace", method: "CreateTab", args: ["demo-ws", "", true, false] }, store, "seed").body.data as string;
        const node = { id: "n-new", data: { blockId: "new-block" } };
        answerRpc("layout.applyIntent", "seed", { tab_id: id, action_id: "t-1", intent: { type: "insert", node } }, store);
        const layout = store.get(`tab:${id}`)!.layoutstate as string;
        expect(JSON.stringify(store.get(`layout:${layout}`)!.rootnode)).toContain("new-block");
        expect(JSON.stringify(panes(store))).toBe(before);
    });
});

describe("the pretend terminal and the editor", () => {
    const keys = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
    const printed = (events: Record<string, unknown>[]) => events.map((e) => atob((e.data as { data64: string }).data64)).join("");

    it("echoes keys, runs a command and keeps the session for a pane shown again", () => {
        const store = createStore("seed");
        store.put({ otype: "block", oid: "t", version: 1, meta: { view: "term" } });
        expect(answerTerminalInput(store, "t", keys("x"))).toEqual([]);
        expect(printed(answerRpc("controllerresync", "seed", { blockid: "t" }, store).events ?? [])).toContain("Demo shell");
        const out = printed(answerTerminalInput(store, "t", keys("pwx\x7fd\r")));
        expect(out).toContain("pwx\b \bd\r\n/acme-web\r\n");
        expect(printed(answerTerminalInput(store, "t", keys("\x1b[A")))).toBe("pwd");
        expect(printed(answerRpc("controllerresync", "seed", { blockid: "t" }, store).events ?? [])).toContain("/acme-web");
    });

    it("keeps a saved file, and the terminal shows it", () => {
        const store = createStore("seed");
        const path = "/acme-web/src/components/Header.tsx";
        answerRpc("writeeditorfile", "seed", { path, content: "// changed\n" }, store);
        expect((answerRpc("readeditorfile", "seed", { path }, store).data as { content: string }).content).toBe("// changed\n");
        expect(runCommand("cat src/components/Header.tsx", store.saved)).toBe("// changed\n");
        expect(runCommand("rm -rf /")).toContain("not part of this demo");
    });
});
it("answers a stored-output read with no file, so a terminal pane goes on to start its shell", async () => {
    installDemoTransport("seed");
    const resp = await fetch("http://demo.local/agentmux/file?zoneid=t&name=term");
    expect(resp.status).toBe(204);
});

it("keeps a changed widget setting and tells the app", () => {
    const store = createStore("seed");
    const set = answerRpc("setconfig", "seed", { "widget:pinned": ["agent"] }, store);
    const sent = set.events?.[0] as { event: string; data: { fullconfig: { settings: Record<string, unknown> } } };
    expect(sent.event).toBe("config");
    expect(sent.data.fullconfig.settings["widget:pinned"]).toEqual(["agent"]);
    answerRpc("setconfig", "seed", { "widget:pinned": null }, store);
    const full = answerRpc("getfullconfig", "seed", undefined, store).data as { settings: Record<string, unknown> };
    expect(full.settings).not.toHaveProperty("widget:pinned");
    expect(full.settings["editor:lsp.enabled"]).toBe(false);
});

describe("the demo's pushes", () => {
    it("reach the app at once, except the agent's reply", () => {
        const store = createStore("seed");
        expect(answerRpc("setconfig", "seed", { "widget:pinned": ["agent"] }, store).delay).toBeUndefined();
        const answered = answerRpc("agentanswer", "seed", { answers: { q: "Stripe" } }, store);
        expect(answered.delay).toBe(REPLY_DELAY_MS);
    });
});

describe("splitting a pane", () => {
    it("opens the Shortcuts pane, not the left-out card", () => {
        const store = createStore("seed");
        const made = answerService({ service: "object", method: "CreateBlock", args: [{ meta: { view: "shortcuts" } }] }, store, "seed");
        const id = (made.body as { data: string }).data;
        expect((store.get(`block:${id}`)?.meta as { view: string }).view).toBe("shortcuts");
    });
});

describe("a closed agent", () => {
    const closeTestsAgent = (store: ReturnType<typeof createStore>) => {
        const block = DEMO.agentBlock;
        answerRpc("pane.removeTab", "seed", { block_id: block }, store);
        answerService({ service: "object", method: "ClosePane", args: [[block]] }, store, "seed");
        return block;
    };
    const meta = (store: ReturnType<typeof createStore>, block: string) => store.get(`block:${block}`)?.meta as Record<string, unknown>;
    const tab = (store: ReturnType<typeof createStore>) => store.get(`tab:${DEMO.tab}`) as Record<string, any>;
    const onScreen = (store: ReturnType<typeof createStore>, block: string) => JSON.stringify(store.get(`layout:${tab(store).layoutstate}`)?.rootnode).includes(block);

    it("keeps running, and Open brings its pane back", () => {
        const store = createStore("seed");
        const block = closeTestsAgent(store);
        expect(meta(store, block)["agent:parked"]).toBe(true);
        expect(onScreen(store, block)).toBe(false);

        const row = seedRuntime(store.story).find((r) => r.block_id === block)!;
        const opened = answerRpc("agent.open", "seed", { agent_id: row.agent_id, tab_id: DEMO.tab, focus: true }, store);
        expect(opened.data).toEqual({ block_id: block, tab_id: DEMO.tab });
        expect(meta(store, block)["agent:parked"]).toBe(false);
        expect(tab(store).blockids).toContain(block);
        expect(onScreen(store, block)).toBe(true);
        expect(opened.events?.length).toBeGreaterThan(0);
    });

    it("stops on Shutdown", () => {
        const store = createStore("seed");
        const block = closeTestsAgent(store);
        expect(answerRpc("agentshutdownpreview", "seed", { blockid: block }, store).data).toMatchObject({ working: false, claims: 0 });
        expect(answerRpc("agentshutdown", "seed", { blockid: block }, store).data).toMatchObject({ status: "quit" });
        expect(seedRuntime(store.story).find((r) => r.block_id === block)?.state).toBe("stopped");
    });
});
