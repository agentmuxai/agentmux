// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The history number in the status bar and its panel: it is the conversation history alone (the server's total), a
 * click opens what it is made of (messages, jekts, thinking, tool calls, tool results), the panel's refresh asks the
 * server to measure again, and the bar asks again often enough that a change shows within the server's cache.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@floating-ui/dom", () => ({ autoUpdate: vi.fn(() => vi.fn()) }));
vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined, usePaneOverlay: vi.fn() }));
vi.mock("@/app/util/menu-position", () => ({
    computeMenuPosition: vi.fn(async () => ({ style: { position: "fixed", left: "0px", top: "0px" } })),
}));

const historyUsageCommand = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { HistoryUsageCommand: (...args: unknown[]) => historyUsageCommand(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { HistoryUsageIndicator, REFRESH_MS } from "./HistoryUsageIndicator";
import { measuredAgo } from "./HistoryUsagePopover";

const GB = 1024 ** 3;
const usage = {
    total_bytes: 1 * GB,
    kinds: [
        { key: "messages", bytes: 0.1 * GB },
        { key: "jekts", bytes: 0 },
        { key: "thinking", bytes: 0.15 * GB },
        { key: "tool_calls", bytes: 0.15 * GB },
        { key: "tool_results", bytes: 0.4 * GB },
        { key: "other", bytes: 0.2 * GB },
    ],
    agents: [{ definition_id: "d1", name: "Lark", bytes: 512 * 1024 * 1024 }],
    computed_at_ms: Date.now() - 3 * 60_000,
};

describe("measuredAgo", () => {
    it("says when the numbers were measured", () => {
        expect(measuredAgo(1_000_000, 1_000_000 + 10_000, "en")).toBe("now");
        expect(measuredAgo(1_000_000, 1_000_000 + 3 * 60_000, "en")).toBe("3 min. ago");
        expect(measuredAgo(1_000_000, 1_000_000 + 125 * 60_000, "en")).toBe("2 hr. ago");
        expect(measuredAgo(5_000, 1_000, "en"), "a clock a little behind is not negative").toBe("now");
    });
});

describe("HistoryUsageIndicator", () => {
    beforeEach(() => {
        historyUsageCommand.mockReset();
        historyUsageCommand.mockResolvedValue(usage);
    });
    afterEach(() => cleanup());

    it("shows the total once it is measured", async () => {
        render(() => <HistoryUsageIndicator />);
        expect(screen.getByRole("button")).toHaveTextContent("…");
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        expect(historyUsageCommand).toHaveBeenCalledWith(expect.anything(), { refresh: false });
    });

    it("opens what the total is made of on a click, with no way to delete and no list of agents", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));

        const dialog = await screen.findByRole("dialog");
        expect(dialog).toHaveTextContent("Conversation history");
        expect(dialog).toHaveTextContent("kept forever");
        expect(dialog.querySelector(".history-usage-total")).toHaveTextContent("1.0 GB");
        expect(dialog.querySelector('[data-kind="messages"]')).toHaveTextContent(/Prose.*102\.4 MB/);
        expect(dialog.querySelector('[data-kind="messages"] .history-usage-label')).toHaveAttribute("data-hover-tip", "What you and the agent wrote");
        expect(dialog.querySelector('[data-kind="thinking"]')).toHaveTextContent("Thinking");
        expect(dialog.querySelector('[data-kind="tool_calls"]')).toHaveTextContent("Tool calls");
        expect(dialog.querySelector('[data-kind="tool_results"]')).toHaveTextContent("Tool results");
        expect(dialog.querySelector('[data-kind="other"]')).toHaveTextContent("Other");
        expect(dialog.querySelector('[data-kind="jekts"]'), "a kind with nothing in it has no row").toBeNull();
        expect(dialog.querySelector('[data-kind="tool_results"] .history-usage-bar-fill')).not.toBeNull();
        expect(dialog.querySelector("[data-agent]"), "the largest-histories list is not in the panel").toBeNull();
        expect(dialog).toHaveTextContent(/Measured 3 min. ago/);
        expect(screen.queryByText(/delete|clear|remove/i)).toBeNull();
    });

    it("asks the server to measure again from the panel", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        historyUsageCommand.mockResolvedValue({ ...usage, total_bytes: 2 * GB });

        fireEvent.click(await screen.findByRole("button", { name: "Measure again" }));

        await waitFor(() => expect(historyUsageCommand).toHaveBeenLastCalledWith(expect.anything(), { refresh: true }));
        await waitFor(() => expect(screen.getAllByText("2.0 GB").length).toBeGreaterThan(0));
    });

    it("keeps the last total when a measurement fails", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        historyUsageCommand.mockRejectedValue(new Error("busy"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        fireEvent.click(await screen.findByRole("button", { name: "Measure again" }));
        await waitFor(() => expect(historyUsageCommand).toHaveBeenCalledTimes(2));
        expect(screen.getAllByText("1.0 GB").length).toBeGreaterThan(0);
    });

    it("does not list the stores that are not the conversation history, nor free space", async () => {
        historyUsageCommand.mockResolvedValue({
            ...usage,
            stores: [{ key: "provider-files", label: "Session files (the CLI's own)", bytes: 2 * GB, files: 100 }],
            reclaimable_bytes: 11 * GB,
        });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        expect(screen.getByRole("button")).toHaveAttribute("data-tip", "Conversation history on this machine");
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog).not.toHaveTextContent(/Not in the total|Reclaimable|Session files/);
        expect(dialog.querySelector("[data-store]")).toBeNull();
    });

    it("shows the total alone when the srv sends no breakdown", async () => {
        historyUsageCommand.mockResolvedValue({ total_bytes: GB, agents: [], computed_at_ms: Date.now() });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector(".history-usage-total")).toHaveTextContent("1.0 GB");
        expect(dialog.querySelector("[data-kind]")).toBeNull();
        expect(dialog.querySelector(".history-usage-subtitle")).toBeNull();
    });

    it("asks again every minute without forcing a measurement, so a change shows within the server's cache", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            render(() => <HistoryUsageIndicator />);
            await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
            historyUsageCommand.mockResolvedValue({ ...usage, total_bytes: 512 * 1024 * 1024 });
            await vi.advanceTimersByTimeAsync(REFRESH_MS + 10);
            await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("512.0 MB"));
            expect(historyUsageCommand).toHaveBeenLastCalledWith(expect.anything(), { refresh: false });
            expect(REFRESH_MS).toBeLessThanOrEqual(60_000);
        } finally {
            vi.useRealTimers();
        }
    });

    it("says which running build holds compression off, in the popover, and says nothing when none does", async () => {
        historyUsageCommand.mockResolvedValue({
            ...usage,
            problem: {
                key: "compression_waiting",
                detail: "agentmux-srv.exe (pid 41372, running since 2026-11-27 20:33 UTC, C:/lab/agentmux-srv.exe) cannot read compressed history; compression waits until it exits",
            },
        });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector('[data-problem="compression_waiting"]')).toHaveTextContent(
            /Compression is waiting: agentmux-srv\.exe \(pid 41372, running since 2026-11-27/,
        );
        cleanup();
        historyUsageCommand.mockResolvedValue(usage);
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        expect((await screen.findByRole("dialog")).querySelector("[data-problem]")).toBeNull();
    });

    it("tells a store it could not read, and a kind from a newer srv is shown as Other", async () => {
        historyUsageCommand.mockResolvedValue({
            ...usage,
            kinds: [{ key: "something_new", bytes: 0.5 * GB }],
            problem: { key: "store_unreadable" },
        });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector('[data-problem="store_unreadable"]')).toHaveTextContent(/could not be read/);
        expect(dialog.querySelector('[data-kind="something_new"]')).toHaveTextContent("Other");
    });
});
