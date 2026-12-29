// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What becomes of open calls when the connection to srv closes. The client, the calls and the connection are the real ones. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isConnectionLost } from "./connection-lost";
import { RpcClient } from "./rpc-client";
import { setDefaultRouter } from "./rpc-util-base";
import { WSControl } from "./ws";

let ws: WSControl;
let client: RpcClient;
/** The calls that went out on the connection, by command. */
let wire: { command: string; reqid: string }[];

beforeEach(() => {
    vi.useFakeTimers();
    wire = [];
    ws = new WSControl("ws://x", "tab", () => {});
    connect();
    client = new RpcClient("tab:t");
    setDefaultRouter({ recvRpcMessage: (message: any) => ws.pushMessage({ wscommand: "rpc", message } as any) } as any);
});
afterEach(() => {
    ws.noReconnect = true;
    ws.open = false;
    vi.useRealTimers();
});

function connect(): void {
    ws.wsConn = { send: (text: string) => wire.push(...[JSON.parse(text).message].filter((m) => m?.reqid)), close: () => {} } as any;
    ws.noReconnect = true;
    ws.onopen({} as Event);
}

function call(command: string): { ended: () => unknown } {
    let ended: unknown;
    client.rpcCall(command, {}, undefined as any).then(
        (value) => (ended = { value }),
        (e) => (ended = e)
    );
    return { ended: () => ended };
}
const settle = () => vi.advanceTimersByTimeAsync(0);
const answer = (command: string) => client.recvRpcMessage({ resid: wire.find((m) => m.command === command)!.reqid, data: "done" });

describe("a call whose connection closes before the answer", () => {
    it("ends, and is not sent again", async () => {
        const sent = call("eventreadhistory");
        await settle();
        expect(wire).toHaveLength(1);
        ws.onclose({ wasClean: false } as CloseEvent);
        await settle();
        expect(isConnectionLost(sent.ended())).toBe(true);
        connect();
        await vi.advanceTimersByTimeAsync(11 * 60_000);
        expect(wire).toHaveLength(1);
    });

    it("ends when the server's new address comes before the old connection is seen closing", async () => {
        const sent = call("eventreadhistory");
        await settle();
        ws.noReconnect = true;
        ws.connectWithTicket = async () => {};
        ws.changeEndpoint("ws://y");
        await settle();
        expect(isConnectionLost(sent.ended())).toBe(true);
    });

    it("goes on when it was not sent yet: it goes out on the next connection and is answered there", async () => {
        ws.onclose({ wasClean: false } as CloseEvent);
        const waits = call("eventreadhistory");
        await settle();
        // A try to connect again that fails closes too.
        ws.opening = true;
        ws.onclose({ wasClean: false } as CloseEvent);
        await settle();
        expect(waits.ended()).toBeUndefined();
        expect(wire).toHaveLength(0);
        connect();
        answer("eventreadhistory");
        await settle();
        expect(waits.ended()).toEqual({ value: "done" });
    });

    it("leaves an answered call as it is", async () => {
        const sent = call("eventreadhistory");
        await settle();
        answer("eventreadhistory");
        await settle();
        ws.onclose({ wasClean: false } as CloseEvent);
        await settle();
        expect(sent.ended()).toEqual({ value: "done" });
    });
});
