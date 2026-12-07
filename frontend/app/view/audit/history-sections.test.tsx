// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HistoryAgent } from "@/types/rpc/HistoryAgent";

const HistoryAgentsCommand = vi.fn();
const HistoryAgentSessionsCommand = vi.fn();
const HistoryUsageCommand = vi.fn();
const HistoryReclaimCommand = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        HistoryAgentsCommand: (...a: unknown[]) => HistoryAgentsCommand(...a),
        HistoryAgentSessionsCommand: (...a: unknown[]) => HistoryAgentSessionsCommand(...a),
        HistoryUsageCommand: (...a: unknown[]) => HistoryUsageCommand(...a),
        HistoryReclaimCommand: (...a: unknown[]) => HistoryReclaimCommand(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// srv's events, fired by the test.
const eventHandlers = new Map<string, Set<() => void>>();
vi.mock("@/app/store/mps", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/mps")>()),
    onMuxEvent: (event: string, handler: () => void) => {
        if (!eventHandlers.has(event)) eventHandlers.set(event, new Set());
        eventHandlers.get(event)!.add(handler);
        return () => eventHandlers.get(event)?.delete(handler);
    },
}));
vi.mock("@/app/store/ws", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/ws")>()),
    addWSReconnectHandler: () => {},
}));
const fireEvent_ = (event: string) => eventHandlers.get(event)?.forEach((h) => h());
const openOrFocusHistoryTab = vi.fn();
vi.mock("@/app/view/agent/open-history-tab", () => ({
    openOrFocusHistoryTab: (...a: unknown[]) => openOrFocusHistoryTab(...a),
}));

import ConversationsSection from "./conversations/conversations-section";
import StorageSection from "./storage/storage-section";

/** The two sections the way the Audit pane drives them: one shown at a time, both kept mounted. */
const HistoryManager = (props: { paneBlockId: string; visible: boolean }) => {
    const [section, setSection] = createSignal<"conversations" | "storage">("conversations");
    return (
        <>
            <button type="button" role="radio" aria-checked={section() === "storage"} onClick={() => setSection("storage")}>
                Storage
            </button>
            <div hidden={section() !== "conversations"}>
                <ConversationsSection paneBlockId={props.paneBlockId} visible={props.visible && section() === "conversations"} meta={undefined} />
            </div>
            <div hidden={section() !== "storage"}>
                <StorageSection paneBlockId={props.paneBlockId} visible={props.visible && section() === "storage"} meta={undefined} />
            </div>
        </>
    );
};

const agent = (id: string, extra: Partial<HistoryAgent> = {}): HistoryAgent => ({
    definition_id: id,
    name: id,
    provider: "claude",
    fork_of: "",
    fork_of_name: "",
    deleted: false,
    current_bytes: 2048,
    archives: 0,
    archive_bytes: 0,
    last_active_ms: Date.now() - 60_000,
    ...extra,
});

describe("the Conversations and Storage sections", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        HistoryAgentsCommand.mockResolvedValue({
            agents: [
                agent("parent-1", { name: "Parent", archives: 2, archive_bytes: 1024 }),
                agent("fork-1", { name: "Parent 2", fork_of: "parent-1", fork_of_name: "Parent" }),
                agent("gone-123456", { name: "", provider: "", deleted: true }),
            ],
        });
        HistoryAgentSessionsCommand.mockResolvedValue({
            sessions: [{ session_id: "s1234567890", cwd: "/work/a", first_ms: 1, last_ms: 2, bytes: 512, archived: true }],
            problems: [],
        });
        HistoryUsageCommand.mockResolvedValue({
            total_bytes: 4096,
            kinds: [
                { key: "messages", bytes: 1024 },
                { key: "tool_results", bytes: 3072 },
            ],
            agents: [],
            computed_at_ms: Date.now(),
        });
    });
    afterEach(() => cleanup());

    it("loads nothing until it is shown", () => {
        render(() => <HistoryManager paneBlockId="warden-1" visible={false} />);
        expect(HistoryAgentsCommand).not.toHaveBeenCalled();
    });

    it("lists every agent with history, forks under their parent, deleted agents included", async () => {
        const { container } = render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
        await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
        const rows = Array.from(container.querySelectorAll("tr[data-agent]")).map((r) => r.getAttribute("data-agent"));
        expect(rows).toEqual(["parent-1", "fork-1", "gone-123456"]);
        expect(screen.getByText("fork of Parent")).toBeInTheDocument();
        expect(screen.getByText("Deleted agent")).toBeInTheDocument();
        expect(screen.getByText(/3 agents · .* kept · 2 archived conversations/)).toBeInTheDocument();
    });

    it("shows an agent's sessions from its record", async () => {
        render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
        await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
        fireEvent.click(screen.getAllByRole("button", { name: "Show sessions" })[0]);
        await waitFor(() => expect(screen.getByText("s1234567")).toBeInTheDocument());
        expect(HistoryAgentSessionsCommand).toHaveBeenCalledWith({}, { definition_id: "parent-1" }, { timeout: 300_000 });
        expect(screen.getByRole("cell", { name: "Archived" })).toBeInTheDocument();
        expect(screen.getByText("/work/a")).toBeInTheDocument();
    });

    describe("live", () => {
        beforeEach(() => {
            eventHandlers.clear();
            vi.useFakeTimers({ shouldAdvanceTime: true });
        });
        afterEach(() => vi.useRealTimers());

        it("reads the list again when srv says a session changed, without a Refresh", async () => {
            render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
            await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
            expect(HistoryAgentsCommand).toHaveBeenCalledTimes(1);
            HistoryAgentsCommand.mockResolvedValue({ agents: [agent("parent-1", { name: "Parent", archives: 3, archive_bytes: 4096 })] });
            fireEvent_("history:sessions:changed");
            await vi.advanceTimersByTimeAsync(600);
            await waitFor(() => expect(screen.getByText(/1 agents · .* kept · 3 archived conversations/)).toBeInTheDocument());
            expect(HistoryAgentsCommand).toHaveBeenCalledTimes(2);
        });

        it("reads it again when an agent is renamed, created or deleted", async () => {
            render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
            await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
            HistoryAgentsCommand.mockResolvedValue({ agents: [agent("parent-1", { name: "Renamed" })] });
            fireEvent_("agents:changed");
            await vi.advanceTimersByTimeAsync(600);
            await waitFor(() => expect(screen.getByText("Renamed")).toBeInTheDocument());
        });

        it("keeps a row's open sessions through a reload, and reads them again for a new archived conversation", async () => {
            render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
            await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
            fireEvent.click(screen.getAllByRole("button", { name: "Show sessions" })[0]);
            await waitFor(() => expect(screen.getByText("s1234567")).toBeInTheDocument());
            expect(HistoryAgentSessionsCommand).toHaveBeenCalledTimes(1);

            // The transcript grew: the row's numbers move, its sessions stay as they are.
            HistoryAgentsCommand.mockResolvedValue({
                agents: [agent("parent-1", { name: "Parent", archives: 2, archive_bytes: 1024, current_bytes: 9999 })],
            });
            fireEvent_("history:sessions:changed");
            await vi.advanceTimersByTimeAsync(600);
            await waitFor(() => expect(HistoryAgentsCommand).toHaveBeenCalledTimes(2));
            expect(screen.getByText("s1234567")).toBeInTheDocument();
            expect(HistoryAgentSessionsCommand).toHaveBeenCalledTimes(1);

            // A conversation was archived: the open sessions are read again.
            HistoryAgentsCommand.mockResolvedValue({ agents: [agent("parent-1", { name: "Parent", archives: 3, archive_bytes: 2048 })] });
            fireEvent_("history:sessions:changed");
            await vi.advanceTimersByTimeAsync(600);
            await waitFor(() => expect(HistoryAgentSessionsCommand).toHaveBeenCalledTimes(2));
            expect(screen.getByText("s1234567")).toBeInTheDocument();
        });

        it("stops following when the section is hidden", async () => {
            const { unmount } = render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
            await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
            unmount();
            fireEvent_("history:sessions:changed");
            await vi.advanceTimersByTimeAsync(600);
            expect(HistoryAgentsCommand).toHaveBeenCalledTimes(1);
        });
    });

    it("opens an agent's conversation as a tab beside Audit", async () => {
        render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
        await waitFor(() => expect(screen.getByText("Parent")).toBeInTheDocument());
        fireEvent.click(screen.getAllByRole("button", { name: "Open conversation" })[0]);
        expect(openOrFocusHistoryTab).toHaveBeenCalledWith({
            currentBlockId: "warden-1",
            agentId: "parent-1",
            provider: "claude",
            agentName: "Parent",
        });
    });

    it("Storage shows the conversation history and what it is made of, and that it is kept forever", async () => {
        const { container } = render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
        fireEvent.click(screen.getByRole("radio", { name: "Storage" }));
        await waitFor(() => expect(container.querySelector(".warden-history-total")).toHaveTextContent(/4\.0 KB.*of conversation history/));
        expect(HistoryUsageCommand).toHaveBeenCalledWith({}, { refresh: false });
        expect(container.querySelector('[data-kind="messages"]')).toHaveTextContent("Prose");
        expect(container.querySelector('[data-kind="messages"] td')).toHaveAttribute("data-hover-tip", "What you and the agent wrote");
        expect(container.querySelector('[data-kind="tool_results"] .warden-history-share-fill')).not.toBeNull();
        expect(screen.getByText(/Agent history is kept forever/)).toBeInTheDocument();
        fireEvent.click(screen.getByRole("button", { name: "Measure again" }));
        await waitFor(() => expect(HistoryUsageCommand).toHaveBeenCalledWith({}, { refresh: true }));
    });

    it("Storage lists no other store, no compression line and no reclaim, even when an older srv sends them", async () => {
        HistoryUsageCommand.mockResolvedValue({
            total_bytes: 4096,
            stores: [{ key: "provider-files", label: "Session files (the CLI's own)", bytes: 9000, files: 12 }],
            kinds: [{ key: "messages", bytes: 4096 }],
            agents: [],
            computed_at_ms: Date.now(),
            compression: { enabled: true, frames: 13321, logical_bytes: 6_600, stored_bytes: 1_000, free_bytes: 11_900_000_000, incremental: false, steady: true },
        });
        const { container } = render(() => <HistoryManager paneBlockId="warden-1" visible={true} />);
        fireEvent.click(screen.getByRole("radio", { name: "Storage" }));
        await waitFor(() => expect(container.querySelector('[data-kind="messages"]')).not.toBeNull());
        expect(container).not.toHaveTextContent(/Not in the total|Session files/);
        expect(screen.queryByTestId("history-compression")).toBeNull();
        expect(screen.queryByTestId("history-reclaim")).toBeNull();
        expect(screen.queryByRole("button", { name: /Reclaim/ })).toBeNull();
        expect(HistoryReclaimCommand).not.toHaveBeenCalled();
    });
});
