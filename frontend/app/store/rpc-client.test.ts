// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A response that arrives with no open request is logged without its body. */

import { afterEach, describe, expect, it, vi } from "vitest";

import { RpcClient } from "./rpc-client";

afterEach(() => {
    vi.restoreAllMocks();
});

describe("a response with no open request", () => {
    it("logs only the id and the command, never the body", () => {
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        const client = new RpcClient("window");
        const token = "tok-do-not-print";
        client.recvRpcMessage({ resid: "resid-late", data: { token } });
        expect(log).toHaveBeenCalledTimes(1);
        expect(log).toHaveBeenCalledWith("rpc response generator not found", {
            resid: "resid-late",
            command: undefined,
        });
        expect(JSON.stringify(log.mock.calls)).not.toContain(token);
        // The same late response is logged once.
        client.recvRpcMessage({ resid: "resid-late", data: { token } });
        expect(log).toHaveBeenCalledTimes(1);
    });

    it("logs a response that has no id the same way, still without the body", () => {
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        const client = new RpcClient("window");
        const reveal = "vault-do-not-print";
        client.recvRpcMessage({ data: { reveal } });
        expect(log).toHaveBeenCalledTimes(1);
        expect(log).toHaveBeenCalledWith("rpc response missing resid", {
            resid: undefined,
            command: undefined,
        });
        expect(JSON.stringify(log.mock.calls)).not.toContain(reveal);
    });
});
