// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The history number in the status bar and its panel: it is the compacted conversation history alone (the server's
 * total), a click opens the breakdown with the other stores under "Not in the total", the panel's refresh asks the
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
    stores: [
        { key: "provider-files", label: "Session files (the CLI's own)", bytes: 2 * GB, files: 100 },
        { key: "pane-history", label: "Pane history (shared)", bytes: 1 * GB, files: 1 },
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

    it("opens the breakdown on a click: each store, the largest agents, and no way to delete", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));

        const dialog = await screen.findByRole("dialog");
        expect(dialog).toHaveTextContent("kept forever");
        expect(dialog.querySelector('[data-store="provider-files"]')).toHaveTextContent("2.0 GB");
        expect(dialog.querySelector('[data-store="pane-history"]')).toHaveTextContent("1.0 GB");
        expect(dialog.querySelector(".history-usage-total")).toHaveTextContent("1.0 GB");
        expect(dialog.querySelector('[data-agent="d1"]')).toHaveTextContent("Lark");
        expect(dialog).toHaveTextContent(/Measured 3 min. ago/);
        expect(screen.queryByText(/delete|clear|remove/i)).toBeNull();
    });

    it("asks the server to measure again from the panel", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        historyUsageCommand.mockResolvedValue({ ...usage, total_bytes: 2 * GB });

        fireEvent.click(await screen.findByRole("button", { name: "Measure again" }));

        await waitFor(() => expect(historyUsageCommand).toHaveBeenLastCalledWith(expect.anything(), { refresh: true }));
        await waitFor(() => expect(screen.getAllByText("2.0 GB").length).toBeGreaterThan(0));
    });

    it("keeps the last total when a measurement fails", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        historyUsageCommand.mockRejectedValue(new Error("busy"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        fireEvent.click(await screen.findByRole("button", { name: "Measure again" }));
        await waitFor(() => expect(historyUsageCommand).toHaveBeenCalledTimes(2));
        expect(screen.getAllByText("1.0 GB").length).toBeGreaterThan(0);
    });

    it("lists the stores that are not the conversation history under Not in the total, with no share of it", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        expect(screen.getByRole("button")).toHaveAttribute("data-tip", "Compacted conversation history on this machine");
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        const outside = dialog.querySelector('[role="group"]')!;
        expect(dialog.querySelector('[data-group="not-in-total"]')).toHaveTextContent("Not in the total");
        expect(outside.querySelector('[data-store="provider-files"]')).toHaveTextContent("2.0 GB");
        expect(outside.querySelector('[data-store="provider-files"] .history-usage-bar-fill')).toBeNull();
        expect(outside.querySelector(".history-usage-bar"), "no bar track at all outside the total").toBeNull();
        expect(outside.querySelector('[data-store="pane-history"]'), "the counted store is not in that group").toBeNull();
        expect(dialog.querySelector('[data-store="pane-history"] .history-usage-bar-fill')).not.toBeNull();
    });

    it("shows the pane store's free space apart, outside the total", async () => {
        historyUsageCommand.mockResolvedValue({ ...usage, reclaimable_bytes: 11 * GB });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector('[data-store="reclaimable"]')).toHaveTextContent("11.0 GB");
        expect(dialog.querySelector('[role="group"] [data-store="reclaimable"]'), "listed under Not in the total").not.toBeNull();
        expect(dialog.querySelector('[data-store="reclaimable"]')).toHaveTextContent("Reclaimable free space");
    });

    it("draws no share bar for the old copies, which are not in the total", async () => {
        historyUsageCommand.mockResolvedValue({
            ...usage,
            stores: [...usage.stores, { key: "channel-copies", label: "Old copies, per version", bytes: 20 * GB, files: 3 }],
        });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        const old = dialog.querySelector('[data-store="channel-copies"]')!;
        expect(old).toHaveTextContent("20.0 GB");
        expect(old.querySelector(".history-usage-bar-fill")).toBeNull();
        expect(dialog.querySelector('[data-store="pane-history"] .history-usage-bar-fill')).not.toBeNull();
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
            compression: { enabled: true, frames: 1, logical_bytes: 1, stored_bytes: 1, waiting: "agentmux-srv.exe (pid 41372, running since 2026-11-27 20:33 UTC, C:/lab/agentmux-srv.exe) can't read compressed history; compression waits until it exits" },
        });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector("[data-compression-waiting]")).toHaveTextContent(/Compression is waiting: agentmux-srv\.exe \(pid 41372, running since 2026-11-27/);
        cleanup();
        historyUsageCommand.mockResolvedValue({ ...usage, compression: { enabled: true, frames: 1, logical_bytes: 1, stored_bytes: 1 } });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        expect((await screen.findByRole("dialog")).querySelector("[data-compression-waiting]")).toBeNull();
    });

    it("shows no Not in the total heading when nothing is outside the total and there is no free space", async () => {
        historyUsageCommand.mockResolvedValue({ ...usage, stores: [usage.stores[1]] });
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector('[data-group="not-in-total"]')).toBeNull();
        expect(dialog.querySelector('[data-store="pane-history"]')).not.toBeNull();
    });

    it("leaves the reclaimable row out when there is nothing to give back", async () => {
        render(() => <HistoryUsageIndicator />);
        await waitFor(() => expect(screen.getByRole("button")).toHaveTextContent("1.0 GB"));
        fireEvent.click(screen.getByRole("button", { name: /Compacted conversation history on this machine/ }));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.querySelector('[data-store="reclaimable"]')).toBeNull();
    });
});
