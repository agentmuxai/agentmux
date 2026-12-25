// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Audit pane's Storage section: the conversation-history total, what it is made of, the one problem a person can act
 * on, and nothing about other stores, free space, compression counts or reclaiming (the store gives space back itself).
 */

import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const historyUsageCommand = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { HistoryUsageCommand: (...args: unknown[]) => historyUsageCommand(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { HistoryStorage } from "./history-storage";

const GB = 1024 ** 3;
const usage = {
    total_bytes: 1 * GB,
    kinds: [
        { key: "messages", bytes: 0.1 * GB },
        { key: "jekts", bytes: 0 },
        { key: "thinking", bytes: 0.2 * GB },
        { key: "tool_calls", bytes: 0.1 * GB },
        { key: "tool_results", bytes: 0.4 * GB },
        { key: "other", bytes: 0.2 * GB },
    ],
    agents: [],
    computed_at_ms: Date.now(),
};

describe("HistoryStorage", () => {
    beforeEach(() => {
        historyUsageCommand.mockReset();
        historyUsageCommand.mockResolvedValue(usage);
    });
    afterEach(() => cleanup());

    it("shows the total and what it is made of, a kind with nothing in it left out", async () => {
        const { container } = render(() => <HistoryStorage visible={true} />);
        await waitFor(() => expect(container.querySelector(".warden-history-total-bytes")).toHaveTextContent("1.0 GB"));
        expect(container).toHaveTextContent("of conversation history on this machine");
        expect(container.querySelector('[data-kind="tool_results"]')).toHaveTextContent("Tool results");
        expect(container.querySelector('[data-kind="tool_results"] .warden-history-share-fill')).not.toBeNull();
        expect(container.querySelector('[data-kind="thinking"]')).toHaveTextContent("Thinking");
        expect(container.querySelector('[data-kind="jekts"]')).toBeNull();
    });

    it("has no other stores, free space, compression line or reclaim button", async () => {
        historyUsageCommand.mockResolvedValue({ ...usage, reclaimable_bytes: 11 * GB, compression: { enabled: true, frames: 3 } });
        const { container } = render(() => <HistoryStorage visible={true} />);
        await waitFor(() => expect(container.querySelector(".warden-history-total-bytes")).toHaveTextContent("1.0 GB"));
        expect(container).not.toHaveTextContent(/Not in the total|Reclaim|compressed|Session files/);
        expect(container.querySelector('[data-testid="history-compression"], [data-testid="history-reclaim"]')).toBeNull();
        expect(screen.queryByRole("button", { name: /Reclaim/ })).toBeNull();
    });

    it("asks once after an error, and again only when the person asks", async () => {
        historyUsageCommand.mockRejectedValue(new Error("srv is down"));
        const { container } = render(() => <HistoryStorage visible={true} />);
        await waitFor(() => expect(container).toHaveTextContent("srv is down"));
        await new Promise((resolve) => setTimeout(resolve, 50));
        expect(historyUsageCommand).toHaveBeenCalledTimes(1);

        historyUsageCommand.mockResolvedValue(usage);
        screen.getByRole("button", { name: "Retry" }).click();
        await waitFor(() => expect(container.querySelector(".warden-history-total-bytes")).toHaveTextContent("1.0 GB"));
        expect(historyUsageCommand).toHaveBeenCalledTimes(2);
    });

    it("says what a person can act on, and only that", async () => {
        historyUsageCommand.mockResolvedValue({ ...usage, problem: { key: "compression_waiting", detail: "agentmux-srv.exe (pid 7)" } });
        const { container } = render(() => <HistoryStorage visible={true} />);
        await waitFor(() => expect(container.querySelector('[data-problem="compression_waiting"]')).toHaveTextContent("Compression is waiting: agentmux-srv.exe (pid 7)"));
    });
});
