// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const historyUsageCommand = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { HistoryUsageCommand: (...args: unknown[]) => historyUsageCommand(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { ConversationHistoryManager } from "./conversation-history-manager";

afterEach(() => {
    cleanup();
    historyUsageCommand.mockReset();
});

describe("Mind → Conversation history", () => {
    it("reuses the HistoryStorage panel and loads it when shown", async () => {
        historyUsageCommand.mockResolvedValue({
            total_bytes: 4096,
            kinds: [{ key: "messages", bytes: 4096 }],
            agents: [],
            computed_at_ms: Date.now(),
        });
        const { container } = render(() => <ConversationHistoryManager visible={true} />);
        await waitFor(() => expect(container.querySelector(".warden-history-total-bytes")).toHaveTextContent("4.0 KB"));
        expect(container.querySelector(".warden-history-storage")).not.toBeNull();
        expect(screen.getByText(/Agent history is kept forever/)).toBeTruthy();
        expect(historyUsageCommand).toHaveBeenCalledWith({}, { refresh: false });
    });

    it("loads nothing until visible", () => {
        render(() => <ConversationHistoryManager visible={false} />);
        expect(historyUsageCommand).not.toHaveBeenCalled();
    });
});
