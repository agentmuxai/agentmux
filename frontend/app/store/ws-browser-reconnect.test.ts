// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A page in a browser has nobody to restart its connection for it: it keeps trying for as long as it is in view, and tries at
// once when the network comes back or the person returns to the tab. A hidden tab stops after a while. The app's own window keeps its limit.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WSControl } from "./ws";

class FakeSocket {
    /** The server takes the connection. */
    static answers = false;
    /** How long a refused connection takes to fail. */
    static failsAfterMs = 0;
    /** A connection neither opens nor fails until the test says so. */
    static hangs = false;
    static made: FakeSocket[] = [];
    state: "connecting" | "open" | "closed" = "connecting";
    onopen: (e: Event) => void = null;
    onmessage: (e: MessageEvent) => void = null;
    onclose: (e: CloseEvent) => void = null;
    constructor() {
        FakeSocket.made.push(this);
        if (FakeSocket.hangs) return;
        if (FakeSocket.answers) setTimeout(() => this.open(), 0);
        else setTimeout(() => this.drop(), FakeSocket.failsAfterMs);
    }
    open() {
        this.state = "open";
        this.onopen?.(new Event("open"));
    }
    drop() {
        this.state = "closed";
        this.onclose?.({ wasClean: false } as CloseEvent);
    }
    sent: string[] = [];
    send(data: string) {
        this.sent.push(data);
    }
    /** A real socket reports its close later, longer when the other side does not answer. */
    static closeWaits = false;
    close() {
        if (FakeSocket.closeWaits) return;
        this.drop();
    }
    /** Connections that are open or being opened. */
    static live() {
        return FakeSocket.made.filter((s) => s.state !== "closed").length;
    }
}

vi.mock("@/util/wsutil", () => ({ newWebSocket: () => new FakeSocket() }));

const MINUTE = 60_000;
let page: WSControl = null;

function browserPage(ticket?: () => Promise<string | null>): WSControl {
    page = new WSControl("ws://127.0.0.1:1", "tab", () => {}, ticket ? { authKey: "", ticket } : undefined, { inBrowser: true });
    return page;
}

function setVisibility(state: "visible" | "hidden") {
    Object.defineProperty(document, "visibilityState", { value: state, configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
}

beforeEach(() => {
    vi.useFakeTimers();
    FakeSocket.made = [];
    FakeSocket.answers = false;
    FakeSocket.failsAfterMs = 0;
    FakeSocket.hangs = false;
    FakeSocket.closeWaits = false;
});

afterEach(() => {
    page?.shutdown();
    page = null;
    vi.clearAllTimers();
    vi.useRealTimers();
    setVisibility("visible");
});

/** Runs the clock until `n` connections have been tried. */
async function untilTried(n: number) {
    for (let i = 0; i < 120 && FakeSocket.made.length < n; i++) await vi.advanceTimersByTimeAsync(MINUTE / 2);
    expect(FakeSocket.made.length).toBeGreaterThanOrEqual(n);
}

describe("a page in a browser that lost its connection", () => {
    it.each([
        ["at once", 0],
        ["after a while", 3_000],
    ])("connects after 25 connections that failed %s", async (_, failsAfterMs) => {
        FakeSocket.failsAfterMs = failsAfterMs;
        const ws = browserPage();
        void ws.connectWithTicket("start");
        await untilTried(25);
        expect(ws.open).toBe(false);
        FakeSocket.answers = true;
        await vi.advanceTimersByTimeAsync(MINUTE + failsAfterMs);
        expect(ws.open).toBe(true);
        expect(FakeSocket.live()).toBe(1);
    });

    it("waits longer between tries, up to once a minute, though each fails at once", async () => {
        void browserPage().connectWithTicket("start");
        await vi.advanceTimersByTimeAsync(3 * MINUTE);
        const early = FakeSocket.made.length;
        expect(early).toBeLessThan(12);
        await vi.advanceTimersByTimeAsync(10 * MINUTE);
        expect(FakeSocket.made.length - early).toBe(10);
    });

    it("tries at once when the network comes back, and only once", async () => {
        const ws = browserPage();
        void ws.connectWithTicket("start");
        await untilTried(12);
        const tried = FakeSocket.made.length;
        await vi.advanceTimersByTimeAsync(5_000);
        expect(FakeSocket.made.length).toBe(tried);
        FakeSocket.answers = true;
        window.dispatchEvent(new Event("online"));
        await vi.advanceTimersByTimeAsync(10);
        expect(ws.open).toBe(true);
        // The try that was waiting for its minute is gone with it.
        await vi.advanceTimersByTimeAsync(1.5 * MINUTE);
        expect(FakeSocket.made.length).toBe(tried + 1);
    });

    it("tries at once when the person comes back to the tab, not when they leave it", async () => {
        const ws = browserPage();
        void ws.connectWithTicket("start");
        await untilTried(12);
        const tried = FakeSocket.made.length;
        await vi.advanceTimersByTimeAsync(5_000);
        FakeSocket.answers = true;
        setVisibility("hidden");
        await vi.advanceTimersByTimeAsync(10);
        expect(FakeSocket.made.length).toBe(tried);
        setVisibility("visible");
        await vi.advanceTimersByTimeAsync(10);
        expect(ws.open).toBe(true);
        expect(FakeSocket.live()).toBe(1);
    });

    it("stops trying after a while in a hidden tab, and starts again when the person comes back to it", async () => {
        const ws = browserPage();
        setVisibility("hidden");
        void ws.connectWithTicket("start");
        await vi.advanceTimersByTimeAsync(60 * MINUTE);
        expect(FakeSocket.made.length).toBe(21);
        // The server is there again: a tab nobody looks at leaves it alone, also when the network changes.
        FakeSocket.answers = true;
        window.dispatchEvent(new Event("online"));
        ws.retryNow();
        await vi.advanceTimersByTimeAsync(60 * MINUTE);
        expect(FakeSocket.made.length).toBe(21);
        setVisibility("visible");
        await vi.advanceTimersByTimeAsync(10);
        expect(ws.open).toBe(true);
        expect(FakeSocket.live()).toBe(1);
    });

    it("gives a hidden tab no new tries when the network keeps changing", async () => {
        const ws = browserPage();
        setVisibility("hidden");
        void ws.connectWithTicket("start");
        for (let i = 0; i < 120; i++) {
            window.dispatchEvent(new Event("online"));
            await vi.advanceTimersByTimeAsync(MINUTE / 2);
        }
        expect(FakeSocket.made.length).toBe(21);
    });

    it("starts the short waits again once the network is back, for a server that needs a few seconds more", async () => {
        const ws = browserPage();
        void ws.connectWithTicket("start");
        await untilTried(12);
        window.dispatchEvent(new Event("online"));
        await vi.advanceTimersByTimeAsync(1_500);
        FakeSocket.answers = true;
        await vi.advanceTimersByTimeAsync(5_000);
        expect(ws.open).toBe(true);
    });

    it("never has two connections: signals during a try, or in a burst, add none", async () => {
        FakeSocket.hangs = true;
        const ws = browserPage();
        void ws.connectWithTicket("start");
        for (let i = 0; i < 5; i++) window.dispatchEvent(new Event("online"));
        setVisibility("visible");
        await vi.advanceTimersByTimeAsync(5 * MINUTE);
        expect(FakeSocket.made.length).toBe(1);

        FakeSocket.hangs = false;
        FakeSocket.made[0].drop();
        await vi.advanceTimersByTimeAsync(MINUTE);
        const tried = FakeSocket.made.length;
        for (let i = 0; i < 20; i++) {
            window.dispatchEvent(new Event("online"));
            setVisibility("visible");
            await vi.advanceTimersByTimeAsync(10);
        }
        // A burst is at most one try a second.
        expect(FakeSocket.made.length - tried).toBeLessThanOrEqual(2);
        FakeSocket.answers = true;
        await vi.advanceTimersByTimeAsync(MINUTE);
        expect(ws.open).toBe(true);
        window.dispatchEvent(new Event("online"));
        await vi.advanceTimersByTimeAsync(MINUTE);
        expect(FakeSocket.live()).toBe(1);
    });

    it("counts a try that got no ticket, and goes on", async () => {
        const ticket = vi.fn<() => Promise<string | null>>().mockRejectedValue(new Error("offline"));
        const ws = browserPage(ticket);
        void ws.connectWithTicket("start");
        for (let i = 0; i < 80 && ticket.mock.calls.length < 25; i++) await vi.advanceTimersByTimeAsync(MINUTE / 2);
        expect(ticket.mock.calls.length).toBeGreaterThanOrEqual(25);
        expect(ws.reconnectTimes).toBeGreaterThan(20);
        ticket.mockResolvedValue("t-1");
        FakeSocket.answers = true;
        await vi.advanceTimersByTimeAsync(MINUTE + 10);
        expect(ws.open).toBe(true);
        expect(FakeSocket.live()).toBe(1);
    });

    it("asks for one ticket when the network comes back while it waits for one", async () => {
        let give: (t: string) => void = () => {};
        const ticket = vi.fn(() => new Promise<string | null>((resolve) => (give = resolve)));
        FakeSocket.answers = true;
        const ws = browserPage(ticket);
        void ws.connectWithTicket("start");
        window.dispatchEvent(new Event("online"));
        await vi.advanceTimersByTimeAsync(5_000);
        expect(ticket).toHaveBeenCalledTimes(1);
        give("t-1");
        await vi.advanceTimersByTimeAsync(10);
        expect(ws.open).toBe(true);
        expect(FakeSocket.made.length).toBe(1);
    });

    it("stays closed after shutdown", async () => {
        const ws = browserPage();
        void ws.connectWithTicket("start");
        await untilTried(3);
        ws.shutdown();
        const tried = FakeSocket.made.length;
        window.dispatchEvent(new Event("online"));
        setVisibility("visible");
        await vi.advanceTimersByTimeAsync(5 * MINUTE);
        expect(FakeSocket.made.length).toBe(tried);
    });
});

describe("the app's own window", () => {
    it("stops after its limit, and no page signal starts it again", async () => {
        page = new WSControl("ws://127.0.0.1:1", "tab", () => {}, { authKey: "k" });
        void page.connectWithTicket("start");
        await vi.advanceTimersByTimeAsync(30 * MINUTE);
        expect(FakeSocket.made.length).toBe(21);
        window.dispatchEvent(new Event("online"));
        setVisibility("visible");
        await vi.advanceTimersByTimeAsync(5 * MINUTE);
        expect(FakeSocket.made.length).toBe(21);
    });
});

describe("a socket the page is closing", () => {
    const call = { wscommand: "rpc", message: { command: "getmeta" } } as any;

    it.each([
        ["silent too long", async () => void (await vi.advanceTimersByTimeAsync(3 * MINUTE))],
        ["closed to reconnect", async () => void page.reconnect(true)],
        ["given a new window label", async () => void page.updateWindowLabel("promoted")],
    ])("queues what is sent before the close event, and sends it on the next socket: %s", async (_, close) => {
        FakeSocket.answers = true;
        page = new WSControl("ws://127.0.0.1:1", "tab", () => {}, { authKey: "k", windowLabel: "pool" });
        void page.connectWithTicket("start");
        await vi.advanceTimersByTimeAsync(0);
        const first = FakeSocket.made[0];
        FakeSocket.closeWaits = true;
        await close();
        first.sent = [];
        page.pushMessage(call);
        expect(first.sent).toEqual([]);
        expect(page.msgQueue).toEqual([call]);
        first.drop();
        await vi.advanceTimersByTimeAsync(MINUTE);
        expect(FakeSocket.made.length).toBeGreaterThan(1);
        expect(FakeSocket.made.at(-1).sent.map((m) => JSON.parse(m))).toContainEqual(call);
        expect(page.msgQueue).toEqual([]);
    });
});
