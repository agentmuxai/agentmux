// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { showDemoNotice } from "../banner";
import { answerRpc, answerTerminalInput, answerService, createStore, type DemoStore } from "./answer";
import { createLog, type DemoLog } from "./log";
import type { DemoMemory } from "./persist";

type Mode = "empty" | "seed";

let active: { store: DemoStore; mode: Mode; log: DemoLog; memory: DemoMemory | null } | null = null;
let socket: DemoSocket | null = null;

/** Replace `fetch` and `WebSocket` so the app talks to the log instead of a server. */
export function installDemoTransport(mode: Mode, memory: DemoMemory | null = null): DemoLog {
    const log = createLog();
    let store = createStore(mode);
    try {
        memory?.load(store);
    } catch (error) {
        // A save that cannot be read back is dropped, not shown half.
        console.warn("demo: the saved state was not usable", error);
        memory?.forget();
        store = createStore(mode);
        memory = null;
    }
    active = { store, mode, log, memory };
    // The turns write to whatever socket the app holds; before it has one, the transcripts keep what was said.
    store.io.emit = (event) => {
        socket?.push(event);
        memory?.changed(store);
    };
    hookConsole(log);
    globalThis.fetch = demoFetch;
    globalThis.WebSocket = DemoSocket as unknown as typeof WebSocket;
    return log;
}

function showNotice(text: string): void {
    if (typeof document !== "undefined") showDemoNotice(text);
}

function textOf(value: unknown): string {
    if (typeof value === "string") return value;
    if (value instanceof Error) return `${value.name}: ${value.message}`;
    try {
        return JSON.stringify(value);
    } catch {
        return String(value);
    }
}

function hookConsole(log: DemoLog): void {
    const origLog = console.log.bind(console);
    const origError = console.error.bind(console);
    console.log = (...args: unknown[]) => {
        const text = args.map(textOf).join(" ");
        if (text.includes("TOTAL initCefMux")) log.mark("booted");
        if (text.includes("Initialization failed")) log.mark("failed");
        origLog(...args);
    };
    console.error = (...args: unknown[]) => {
        const text = args.map(textOf).join(" ");
        log.noteError(text);
        if (text.includes("Initialization failed")) log.mark("failed");
        origError(...args);
    };
}

function demoFetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const session = active;
    // No pane has stored output in the page. "No file" lets a terminal pane carry on and start its shell.
    if (session && pathOf(url) === "/agentmux/file") return Promise.resolve(new Response(null, { status: 204 }));
    if (!session || !url.includes("/agentmux/service")) {
        session?.log.note("http", `http ${pathOf(url)}`, "empty");
        return Promise.resolve(json({ data: null }));
    }
    const call = readCall(init?.body);
    const answered = answerService(call, session.store, session.mode);
    session.memory?.changed(session.store);
    session.log.note("service", `${call.service}.${call.method}`, answered.answer, answered.target);
    return Promise.resolve(json(answered.body));
}

function pathOf(url: string): string {
    try {
        return new URL(url, "http://demo.example").pathname;
    } catch {
        return url.slice(0, 80);
    }
}

function readCall(body: BodyInit | null | undefined): { service: string; method: string; args: unknown[] } {
    try {
        const parsed = JSON.parse(String(body ?? "{}")) as { service?: string; method?: string; args?: unknown[] };
        return { service: parsed.service ?? "?", method: parsed.method ?? "?", args: parsed.args ?? [] };
    } catch {
        return { service: "?", method: "?", args: [] };
    }
}

function json(body: unknown): Response {
    return new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
}

/** An event as the socket carries it. */
function eventFrame(event: unknown): unknown {
    return { eventtype: "rpc", data: { command: "eventrecv", data: event } };
}

/** A socket that answers RPC frames and never leaves the page. */
class DemoSocket {
    static CONNECTING = 0;
    static OPEN = 1;
    static CLOSING = 2;
    static CLOSED = 3;
    readyState = DemoSocket.OPEN;
    url: string;
    protocol = "";
    binaryType: BinaryType = "blob";
    bufferedAmount = 0;
    extensions = "";
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onclose: ((event: CloseEvent) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;

    constructor(url: string) {
        this.url = String(url);
        socket = this;
        queueMicrotask(() => this.onopen?.(new Event("open")));
        // Like srv, say the version as soon as the socket opens; without it the app offers to reload.
        this.deliverAsync(eventFrame({ event: "srvinfo", data: { version: __AGENTMUX_VERSION__ } }));
    }

    send(data: string): void {
        let msg: { type?: string; wscommand?: string; message?: { command?: string; reqid?: string; data?: unknown } };
        try {
            msg = JSON.parse(data);
        } catch {
            return;
        }
        if (msg.type === "ping") {
            this.deliverAsync({ type: "pong", stime: Date.now() });
            return;
        }
        if (!active) return;
        if (msg.wscommand === "rpc") {
            const command = msg.message?.command;
            if (!command) return;
            const { store, memory } = active;
            const answered = answerRpc(command, active.mode, msg.message?.data, store);
            memory?.changed(store);
            active.log.note("rpc", command, answered.answer);
            if (answered.notice) showNotice(answered.notice);
            for (const event of answered.events ?? []) setTimeout(() => this.deliver(eventFrame(event)), answered.delay ?? 0);
            for (const step of answered.later ?? []) {
                setTimeout(() => {
                    for (const event of step.make()) this.deliver(eventFrame(event));
                    memory?.changed(store);
                }, step.after);
            }
            if (msg.message?.reqid) {
                // Answer on the next microtask: the app registers its open request after it sends,
                // so a synchronous answer would arrive before the request is in the table.
                this.deliverAsync({ eventtype: "rpc", data: { resid: msg.message.reqid, data: answered.data } });
            }
            return;
        }
        // A frame that is not an RPC still has to be on the tape (blockinput, a route announce).
        if (msg.wscommand === "blockinput") {
            // A terminal pane's keys go to the pretend shell; anything else that takes keys says where it is.
            const { blockid, inputdata64 } = msg as { blockid?: unknown; inputdata64?: unknown };
            const events = answerTerminalInput(active.store, blockid, inputdata64);
            active.memory?.changed(active.store);
            for (const event of events) queueMicrotask(() => this.deliver(eventFrame(event)));
            if (!events.length) showNotice("This is a demo — nothing you type leaves the page.");
        }
        if (msg.wscommand) active.log.note("ws", msg.wscommand, "empty");
        else if (msg.type) active.log.note("ws", msg.type, "empty");
    }

    /** An event of the demo's own, not an answer to anything. */
    push(event: unknown): void {
        this.deliver(eventFrame(event));
    }

    close(): void {
        this.readyState = DemoSocket.CLOSED;
        this.onclose?.(new CloseEvent("close"));
    }

    addEventListener(): void {}
    removeEventListener(): void {}
    dispatchEvent(): boolean {
        return true;
    }

    private deliver(payload: unknown): void {
        this.onmessage?.(new MessageEvent("message", { data: JSON.stringify(payload) }));
    }

    private deliverAsync(payload: unknown): void {
        queueMicrotask(() => this.deliver(payload));
    }
}
