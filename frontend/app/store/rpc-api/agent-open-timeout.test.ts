// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `agent.open` and `agent.start` run the launch itself on srv, and a first launch installs the harness's pinned
 * CLI: srv waits up to `AGENT_OPEN_INSTALL_WAIT_SECS` (150 s) for that before it tells the caller to retry
 * (`crates/srv/src/server/app_api/agent_open.rs`). The RPC client's 5 s default used to cancel the call first,
 * and the command palette reported "EC-TIME: timeout (5000ms)" for an open that was still going (#49374).
 * The calls wait far past that install cap; a caller can still choose its own.
 */

import { describe, expect, it, vi } from "vitest";
import { GeneratedApi } from "./generated";

const client = () => ({ rpcCall: vi.fn().mockResolvedValue({ block_id: "b1" }) }) as any;

describe("agent.open's timeout", () => {
    it("waits above the 150 s a first launch may spend installing its CLI", async () => {
        const c = client();
        await GeneratedApi.AgentOpenCommand(c, { agent_id: "a1" } as any);
        const [command, , opts] = c.rpcCall.mock.calls[0];
        expect(command).toBe("agent.open");
        expect(opts.timeout).toBeGreaterThan(150_000);
    });

    it("lets a caller choose its own", async () => {
        const c = client();
        await GeneratedApi.AgentOpenCommand(c, { agent_id: "a1" } as any, { timeout: 1000 });
        expect(c.rpcCall.mock.calls[0][2].timeout).toBe(1000);
    });
});

describe("agent.start's timeout", () => {
    it("waits above the 150 s a first start may spend installing its CLI", async () => {
        const c = client();
        await GeneratedApi.AgentStartCommand(c, { agent_id: "a1" } as any);
        const [command, , opts] = c.rpcCall.mock.calls[0];
        expect(command).toBe("agent.start");
        expect(opts.timeout).toBeGreaterThan(150_000);
    });
});
