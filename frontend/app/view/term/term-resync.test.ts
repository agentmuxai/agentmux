// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const reconnect = vi.hoisted(() => [] as Array<() => void>);
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: (handler: () => void) => reconnect.push(handler) }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { setBackendStatusAtom } from "@/app/store/backendStatus";
import type { ConnStatus } from "@/types/rpc/ConnStatus";
import { followTermResync } from "./term-resync";

const conn = (status: string) => ({ status, connected: status === "connected" }) as unknown as ConnStatus;
const socketReconnects = () => reconnect.forEach((handler) => handler());

describe("followTermResync", () => {
    const resync = vi.fn();
    let term: { hasResized: boolean; resyncController: typeof resync } | null;
    let dispose = () => {};
    let setConn: (status: ConnStatus) => void;

    beforeEach(() => {
        resync.mockClear();
        term = { hasResized: true, resyncController: resync };
        setBackendStatusAtom("connecting");
        createRoot((d) => {
            dispose = d;
            const [connStatus, set] = createSignal(conn("connected"));
            setConn = set;
            followTermResync(connStatus, () => term);
        });
    });
    afterEach(() => dispose());

    it("asks for the shell again when the page is connected again, though nothing else changed", () => {
        expect(resync).not.toHaveBeenCalled();
        socketReconnects();
        expect(resync).toHaveBeenCalledTimes(1);
    });

    it("does not bring back a shell the person ended, after a short drop of the network", () => {
        socketReconnects();
        expect(resync).toHaveBeenCalledWith("page reconnected", { norespawn: true });
    });

    it("leaves a terminal that is still starting to its own first start, and a closed one alone", () => {
        term!.hasResized = false;
        socketReconnects();
        term = null;
        socketReconnects();
        term = { hasResized: true, resyncController: resync };
        dispose();
        socketReconnects();
        expect(resync).not.toHaveBeenCalled();
    });

    it("still does so when the desktop app's own server is back, and when the connection of a remote one is", () => {
        setBackendStatusAtom("running");
        expect(resync).toHaveBeenLastCalledWith("backend-restart");
        setConn(conn("disconnected"));
        resync.mockClear();
        setConn(conn("connected"));
        expect(resync).toHaveBeenLastCalledWith("resync handler");
    });
});
