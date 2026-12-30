// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { expectOperatorProof, proveOperatorConnection, resetOperatorProofForTests } from "./operator-proof";
import { MessageTooLargeError } from "./message-too-large";
import { WSControl, addWSReconnectHandler, addWSSubscriptionHandler } from "./ws";

class FakeSocket {
    sent: string[] = [];
    closed = 0;
    onopen: (e: Event) => void = null;
    onmessage: (e: MessageEvent) => void = null;
    onclose: (e: CloseEvent) => void = null;
    send(msg: string) {
        this.sent.push(msg);
    }
    close() {
        this.closed++;
    }
}

let lastSocket: FakeSocket = null;
let lastCall: { url: string; headers: Record<string, string> | null } = null;
let lastUrl: string = null;
let socketsMade = 0;

const cmd = (fields: Record<string, unknown>) => fields as unknown as WSCommandType;

vi.mock("@/util/wsutil", () => ({
    newWebSocket: (url: string, headers: Record<string, string> | null) => {
        lastCall = { url, headers };
        lastUrl = url;
        socketsMade++;
        lastSocket = new FakeSocket();
        return lastSocket;
    },
}));

describe("WSControl window identity", () => {
    it("names the CEF window on a host connection", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, {
            authKey: "k",
            windowLabel: "window-pool-7",
        });
        ws.connectNow("test");
        expect(lastUrl).toContain("/ws?tabid=tab");
        expect(lastUrl).toContain("windowLabel=window-pool-7");
    });

    it("does not name a window on a web-host connection", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        expect(lastUrl).not.toContain("windowLabel");
    });

    it("reconnects with the new label when a pane-pool floater is renamed", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, {
            authKey: "k",
            windowLabel: "floating-pool-1",
        });
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.updateWindowLabel("floating-abc");
        expect(lastSocket.closed).toBe(1);
        ws.open = false;
        ws.connectNow("test");
        expect(lastUrl).toContain("windowLabel=floating-abc");
    });
});

describe("WSControl stream liveness", () => {
    it("closes a stream that has sent nothing for two minutes instead of pinging into it", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const sent = lastSocket.sent.length;
        // srv pings every 10 s and answers this window's pings: two minutes of silence is a wedged stream.
        ws.lastInboundMs = Date.now() - 121_000;
        ws.sendPing();
        expect(lastSocket.closed).toBe(1);
        expect(lastSocket.sent).toHaveLength(sent);
    });

    it("keeps pinging a live stream", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.lastInboundMs = Date.now();
        ws.sendPing();
        expect(lastSocket.closed).toBe(0);
        expect(JSON.parse(lastSocket.sent.at(-1))).toMatchObject({ type: "ping" });
    });

    it("counts every inbound frame, pings included, as the stream being alive", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.lastInboundMs = 1;
        lastSocket.onmessage({ data: JSON.stringify({ type: "ping", stime: 1 }) } as MessageEvent);
        expect(ws.lastInboundMs).toBeGreaterThan(1);
    });
});

describe("WSControl message queue", () => {
    afterEach(() => {
        vi.useRealTimers();
    });

    it("sends everything queued before the socket opened, in order, as soon as it opens", () => {
        vi.useFakeTimers();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        for (let i = 0; i < 16; i++) {
            ws.pushMessage(cmd({ wscommand: "eventsub", n: i }));
        }
        ws.pushMessage(cmd({ wscommand: "rpc", command: "getfullconfig" }));
        expect(lastSocket.sent).toHaveLength(0);

        lastSocket.onopen(new Event("open"));

        // No timer has run: the whole queue went out synchronously on open.
        const sent = lastSocket.sent.map((m) => JSON.parse(m));
        expect(sent).toHaveLength(17);
        expect(sent.slice(0, 16).map((m) => m.n)).toEqual([...Array(16).keys()]);
        expect(sent[16].command).toBe("getfullconfig");
        expect(ws.msgQueue).toHaveLength(0);
    });

    it("keeps queued paste chunks paced, and keeps order with messages pushed meanwhile", () => {
        vi.useFakeTimers();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        ws.pushMessage(cmd({ wscommand: "eventsub", tag: "sub" }));
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "in1" }));
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "in2" }));
        ws.pushMessage(cmd({ wscommand: "rpc", tag: "rpc" }));
        const tags = () => lastSocket.sent.map((m) => JSON.parse(m).tag);

        lastSocket.onopen(new Event("open"));
        expect(tags()).toEqual(["sub", "in1"]);

        // Pushed while the drain is paused: queued behind, not sent ahead.
        ws.pushMessage(cmd({ wscommand: "rpc", tag: "late" }));
        expect(tags()).toEqual(["sub", "in1"]);

        vi.advanceTimersByTime(5);
        expect(tags()).toEqual(["sub", "in1", "in2"]);
        vi.advanceTimersByTime(5);
        expect(tags()).toEqual(["sub", "in1", "in2", "rpc", "late"]);
        expect(ws.msgQueue).toHaveLength(0);

        ws.pushMessage(cmd({ wscommand: "rpc", tag: "direct" }));
        expect(tags().at(-1)).toBe("direct");
    });

    it("sends what the reconnect handlers push before the queued backlog", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        let resubscribe = false;
        addWSReconnectHandler(() => {
            if (resubscribe) {
                ws.pushMessage(cmd({ wscommand: "eventsub", tag: "resub" }));
            }
        });
        ws.connectNow("test");
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "queued-input" }));
        ws.pushMessage(cmd({ wscommand: "rpc", tag: "queued-rpc" }));
        resubscribe = true;

        lastSocket.onopen(new Event("open"));

        expect(lastSocket.sent.map((m) => JSON.parse(m).tag)).toEqual(["resub", "queued-input"]);
    });

    it("sends directly once open", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.pushMessage(cmd({ wscommand: "rpc", command: "x" }));
        expect(lastSocket.sent.map((m) => JSON.parse(m).command)).toEqual(["x"]);
    });
});

describe("WSControl holds the window's keystrokes until its proof settles", () => {
    afterEach(() => {
        vi.useRealTimers();
        resetOperatorProofForTests();
    });

    it("sends a keystroke and a resize after the proof, in order, and everything else at once", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        expectOperatorProof();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "key" }));
        ws.pushMessage(cmd({ wscommand: "setblocktermsize", tag: "size" }));
        ws.pushMessage(cmd({ wscommand: "rpc", tag: "other" }));
        // The call that is not input goes after the held ones, as before: order is kept.
        expect(lastSocket.sent).toHaveLength(0);
        let finish: () => void;
        const proving = proveOperatorConnection({
            challenge: async () => ({ nonce: "n" }),
            attest: () => new Promise<void>((resolve) => (finish = resolve)),
        });
        await vi.advanceTimersByTimeAsync(0);
        expect(lastSocket.sent).toHaveLength(0);
        finish();
        await proving;
        await vi.advanceTimersByTimeAsync(20);
        expect(lastSocket.sent.map((m) => JSON.parse(m).tag).filter((t) => t !== undefined)).toEqual(["key", "size", "other"]);
    });

    it("sends them anyway when no proof comes, so srv's answer is the refusal", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        expectOperatorProof();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "key" }));
        expect(lastSocket.sent).toHaveLength(0);
        await vi.advanceTimersByTimeAsync(10_100);
        expect(lastSocket.sent.map((m) => JSON.parse(m).tag).filter((t) => t !== undefined)).toEqual(["key"]);
    });

    it("proves the connection again when srv refuses an input as unproven, and holds what follows", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        let finish: () => void = () => {};
        const attest = vi
            .fn<(nonce: string) => Promise<void>>()
            .mockResolvedValueOnce(undefined)
            .mockImplementationOnce(() => new Promise<void>((resolve) => (finish = resolve)));
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest });
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const tags = () => lastSocket.sent.map((m) => JSON.parse(m).tag).filter((t) => t !== undefined);
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "before" }));
        expect(tags()).toEqual(["before"]);
        lastSocket.onmessage({ data: JSON.stringify({ type: "bus:error", error: "FORBIDDEN: x (this connection isn't the AgentMux window)" }) } as MessageEvent);
        await vi.advanceTimersByTimeAsync(0);
        expect(attest).toHaveBeenCalledTimes(2);
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "after" }));
        expect(tags()).toEqual(["before"]);
        finish();
        await vi.advanceTimersByTimeAsync(20);
        expect(tags()).toEqual(["before", "after"]);
        // A refusal that is not about the proof leaves it alone.
        lastSocket.onmessage({ data: JSON.stringify({ type: "bus:error", error: "FORBIDDEN: an agent writes into its own terminal" }) } as MessageEvent);
        await vi.advanceTimersByTimeAsync(0);
        expect(attest).toHaveBeenCalledTimes(2);
    });

    it("holds a raw subscription for a sensitive event until the proof, and sends the launcher's at once", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        expectOperatorProof();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        // What the reconnect handlers repeat: subscriptions sent without RpcClient.
        addWSReconnectHandler(() => {
            ws.pushMessage(cmd({ wscommand: "rpc", message: { command: "eventsub", data: { event: "blockfile", scopes: ["block:x"] } } }));
        });
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const events = () => lastSocket.sent.map((m) => JSON.parse(m).message?.data?.event).filter((e) => e !== undefined);
        expect(events()).toEqual([]);
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest: async () => {} });
        await vi.advanceTimersByTimeAsync(20);
        expect(events()).toEqual(["blockfile"]);
        ws.pushMessage(cmd({ wscommand: "rpc", message: { command: "eventsub", data: { event: "notification" } } }));
        expect(events()).toEqual(["blockfile", "notification"]);
    });

    it("repeats the subscriptions when the proof lands after the wait gave up, since srv refused the first ones", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        expectOperatorProof();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        let handlerRuns = 0;
        addWSSubscriptionHandler(() => {
            handlerRuns++;
            ws.pushMessage(cmd({ wscommand: "rpc", message: { command: "eventsub", data: { event: "blockfile", scopes: ["block:late"] } } }));
        });
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const runsAtOpen = handlerRuns;
        let finish: () => void = () => {};
        const proving = proveOperatorConnection({
            challenge: async () => ({ nonce: "n" }),
            attest: () => new Promise<void>((resolve) => (finish = resolve)),
        });
        // Past the wait: the subscription went out unproven.
        await vi.advanceTimersByTimeAsync(10_100);
        expect(handlerRuns).toBe(runsAtOpen);
        const subscriptions = () => lastSocket.sent.filter((m) => JSON.parse(m).message?.data?.scopes?.[0] === "block:late").length;
        expect(subscriptions()).toBe(1);
        finish();
        await proving;
        await vi.advanceTimersByTimeAsync(20);
        // The handler list is the module's, so an earlier test's connection whose proof settles now may run it too: at least once.
        expect(handlerRuns).toBeGreaterThan(runsAtOpen);
        expect(subscriptions()).toBeGreaterThan(1);
    });

    it("repeats the subscriptions when a proof that failed at once lands on a retry", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        expectOperatorProof();
        vi.spyOn(console, "warn").mockImplementation(() => {});
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        let handlerRuns = 0;
        addWSSubscriptionHandler(() => {
            handlerRuns++;
            ws.pushMessage(cmd({ wscommand: "rpc", message: { command: "eventsub", data: { event: "blockfile", scopes: ["block:fast"] } } }));
        });
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const runsAtOpen = handlerRuns;
        let fail = 1;
        const proven = await proveOperatorConnection({
            challenge: async () => ({ nonce: "n" }),
            attest: async () => {
                if (fail-- > 0) throw new Error("the host is not ready");
            },
        });
        // Refused at once: the proof has settled, so nothing waited for it and nothing repeats yet.
        expect(proven).toBe(false);
        await vi.advanceTimersByTimeAsync(1_000);
        expect(handlerRuns).toBe(runsAtOpen);
        await vi.advanceTimersByTimeAsync(5_000);
        expect(handlerRuns).toBeGreaterThan(runsAtOpen);
    });

    it("does not repeat them when the proof came in time, or never comes", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        expectOperatorProof();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        let handlerRuns = 0;
        addWSSubscriptionHandler(() => {
            handlerRuns++;
            ws.pushMessage(cmd({ wscommand: "rpc", message: { command: "eventsub", data: { event: "blockfile", scopes: ["block:y"] } } }));
        });
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const runsAtOpen = handlerRuns;
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest: async () => {} });
        await vi.advanceTimersByTimeAsync(20_000);
        expect(handlerRuns).toBe(runsAtOpen);
        // A proof that is refused leaves nothing to repeat.
        resetOperatorProofForTests();
        expectOperatorProof();
        const ws2 = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws2.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const before = handlerRuns;
        const refused = proveOperatorConnection({
            challenge: async () => ({ nonce: "n" }),
            attest: () => new Promise<void>((_, reject) => setTimeout(() => reject(new Error("no")), 15_000)),
        });
        vi.spyOn(console, "warn").mockImplementation(() => {});
        await vi.advanceTimersByTimeAsync(16_000);
        await refused;
        expect(handlerRuns).toBe(before);
    });

    it("repeats only the subscriptions, not the other reconnect handlers (which would prove the connection again), and once per proof", async () => {
        vi.useFakeTimers();
        resetOperatorProofForTests();
        const attest = vi.fn<(nonce: string) => Promise<void>>().mockResolvedValueOnce(undefined);
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest });
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        let plainRuns = 0;
        let subscriptionRuns = 0;
        addWSReconnectHandler(() => void plainRuns++);
        addWSSubscriptionHandler(() => void subscriptionRuns++);
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const plainAtOpen = plainRuns;
        const subscriptionsAtOpen = subscriptionRuns;
        let finish: () => void = () => {};
        attest.mockImplementationOnce(() => new Promise<void>((resolve) => (finish = resolve)));
        const refused = JSON.stringify({ type: "bus:error", error: "FORBIDDEN: x (this connection isn't the AgentMux window)" });
        // A burst of refused inputs during one proof.
        for (let i = 0; i < 3; i++) lastSocket.onmessage({ data: refused } as MessageEvent);
        await vi.advanceTimersByTimeAsync(0);
        expect(attest).toHaveBeenCalledTimes(2);
        finish();
        await vi.advanceTimersByTimeAsync(20);
        expect(plainRuns).toBe(plainAtOpen);
        // The module's handler list is shared with earlier tests' connections: this connection's repeat is one run of the list.
        expect(subscriptionRuns).toBe(subscriptionsAtOpen + 1);
    });

    it("does not hold anything when there is no host to prove the connection", () => {
        resetOperatorProofForTests();
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {});
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        ws.pushMessage(cmd({ wscommand: "blockinput", tag: "key" }));
        expect(lastSocket.sent).toHaveLength(1);
    });
});

describe("WSControl connecting with a ticket", () => {
    const AUTH = (ticket?: () => Promise<string | null>) => ({ authKey: "the-key", ...(ticket ? { ticket } : {}) });

    it("opens with the ticket in the URL and no key when it is given one, and asks again at every connect", async () => {
        const ticket = vi.fn().mockResolvedValueOnce("t-1").mockResolvedValueOnce("t-2");
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, AUTH(ticket));
        await ws.connectWithTicket("first");
        expect(lastCall).toEqual({ url: "ws://127.0.0.1:1/ws?tabid=tab&ticket=t-1", headers: null });
        ws.opening = false; // the first connection closed
        await ws.connectWithTicket("second");
        expect(lastCall.url).toBe("ws://127.0.0.1:1/ws?tabid=tab&ticket=t-2");
        expect(ticket).toHaveBeenCalledTimes(2);
    });

    it("never opens with the key when no ticket is given or asking for one fails: it asks again later", async () => {
        vi.useFakeTimers();
        try {
            for (const ticket of [async () => null, async () => Promise.reject(new Error("no"))]) {
                const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, AUTH(ticket as () => Promise<string | null>));
                socketsMade = 0;
                await ws.connectWithTicket("test");
                expect(socketsMade, "no socket without a ticket").toBe(0);
                expect(ws.reconnectTimes, "a retry is scheduled").toBe(1);
                ws.noReconnect = true; // the test ends this control's retries
            }
        } finally {
            vi.useRealTimers();
        }
    });

    it("opens a socket with a ticket on the retry once the credential is there", async () => {
        vi.useFakeTimers();
        try {
            const ticket = vi.fn().mockResolvedValueOnce(null).mockResolvedValueOnce("t-late");
            const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, AUTH(ticket));
            socketsMade = 0;
            await ws.connectWithTicket("first");
            expect(socketsMade).toBe(0);
            await vi.advanceTimersByTimeAsync(1000);
            expect(lastCall).toEqual({ url: "ws://127.0.0.1:1/ws?tabid=tab&ticket=t-late", headers: null });
        } finally {
            vi.useRealTimers();
        }
    });

    it("connects at once, with no asking, when it has no way to ask", () => {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, AUTH());
        lastCall = null;
        void ws.connectWithTicket("test");
        expect(lastCall).toEqual({ url: "ws://127.0.0.1:1/ws?tabid=tab", headers: { "X-AuthKey": "the-key" } });
    });

    it("opens one connection when the window is renamed while it waits for its ticket, named by the new label", async () => {
        let give: (ticket: string) => void = () => {};
        const ticket = vi.fn(() => new Promise<string | null>((resolve) => (give = resolve)));
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, { ...AUTH(ticket), windowLabel: "floating-pool-1" });
        socketsMade = 0;
        const connecting = ws.connectWithTicket("first");
        ws.updateWindowLabel("floating-abc");
        expect(socketsMade).toBe(0);
        give("t-1");
        await connecting;
        expect(socketsMade).toBe(1);
        expect(lastCall.url).toBe("ws://127.0.0.1:1/ws?tabid=tab&windowLabel=floating-abc&ticket=t-1");
    });

    it("uses a ticket once: the connection after it asks for its own", async () => {
        const ticket = vi.fn().mockResolvedValue(null);
        const ws = new WSControl("ws://127.0.0.1:1", "tab", () => {}, AUTH(ticket));
        ws.pendingTicket = "left-over";
        ws.connectNow("test");
        expect(lastCall.url).toContain("ticket=left-over");
        expect(ws.pendingTicket).toBeNull();
    });
});

describe("a message too large to send", () => {
    function open(got: unknown[]) {
        const ws = new WSControl("ws://127.0.0.1:1", "tab", (e) => void got.push(e));
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        return ws;
    }
    const call = (command: string, bytes: number) => cmd({ wscommand: "rpc", message: { command, reqid: "r1", data: "x".repeat(bytes) } });

    // The Editor opens files up to 10 MB (srv's MAX_EDITOR_FILE_BYTES), and a save carries the whole file.
    it("sends a save of the largest file the Editor opens", async () => {
        const got: unknown[] = [];
        const ws = open(got);
        const sent = lastSocket.sent.length;
        ws.pushMessage(call("writeeditorfile", 10_000_000));
        await Promise.resolve();
        expect(got).toEqual([]);
        expect(lastSocket.sent).toHaveLength(sent + 1);
    });

    // Under the 16 MB frame srv takes: a save over that would end the connection instead of being refused.
    it("refuses a save that is over the frame srv takes", async () => {
        const got: unknown[] = [];
        const ws = open(got);
        const sent = lastSocket.sent.length;
        ws.pushMessage(call("writeeditorfile", 16 * 1024 * 1024));
        await Promise.resolve();
        expect(lastSocket.sent).toHaveLength(sent);
        expect(got).toEqual([{ eventtype: "rpc", data: { resid: "r1", error: MessageTooLargeError } }]);
    });

    it("ends its call with an error at once, and sends nothing", async () => {
        const got: unknown[] = [];
        const ws = new WSControl("ws://127.0.0.1:1", "tab", (e) => void got.push(e));
        ws.connectNow("test");
        lastSocket.onopen(new Event("open"));
        const sent = lastSocket.sent.length;
        ws.pushMessage(call("setmeta", 6 * 1024 * 1024));
        expect(got).toEqual([]);
        await Promise.resolve();
        expect(lastSocket.sent).toHaveLength(sent);
        expect(got).toEqual([{ eventtype: "rpc", data: { resid: "r1", error: MessageTooLargeError } }]);
    });
});
