// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory → History: an agent's entries with the words they stand on and where they were said, the topic filter, the passes,
// and the one place the person is asked whether conversations may be read. Opening it only reads. Undo is the one write.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    HistoryLayerCommand: vi.fn(),
    HistoryUndoPassCommand: vi.fn(),
    SetConfigCommand: vi.fn(),
    HistoryEntryLocationCommand: vi.fn(),
    DreamsListCommand: vi.fn(),
    DreamAllPlanCommand: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/agent/components/agent-definition-hooks", () => ({
    useAgentDefinitions: () => [
        () => [
            { id: "b", name: "Birch", slug: "birch", provider: "claude", is_seeded: 0 },
            { id: "a", name: "Elm", slug: "elm", provider: "codex", is_seeded: 0 },
            { id: "t", name: "Template", slug: "template", provider: "claude", is_seeded: 1 },
        ],
        () => false,
    ],
}));
const openHistory = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/agent/open-history-tab", () => ({
    openOrFocusHistoryTab: (...args: unknown[]) => openHistory(...args),
}));

vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => ({ getNodeByBlockId: (id: string) => ({ id: `pane of ${id}` }) }) }));

import type { MemorySection } from "@/app/store/section-panes";
import type { SectionPaneModel } from "@/app/view/section-pane/section-pane";
import { DreamsManager } from "./dreams-manager";
import { HistoryLayerManager } from "./history-layer-manager";

function reply(over: Record<string, unknown> = {}) {
    return {
        answer: {
            agent: { id: "b", name: "Birch" },
            history_on: true,
            lessons_on: true,
            dreams_on: true,
            route_ready: true,
            topics: [
                { id: "t1", name: "Nightly pass", description: "when the pass runs", last_seen_ms: 5, entries: 1 },
                { id: "t2", name: "Status bar", description: "what the bar shows", last_seen_ms: 4, entries: 1 },
            ],
            entries: [
                { id: "e1", topic_id: "t1", kind: "decision", text: "The pass is skipped on battery.", session_id: "abcdef1234567890", first_pos: 0, last_pos: 2, quote: "skip it on battery", pass_id: "p1", created_at_ms: 1_700_000_000_000 },
                { id: "e2", topic_id: "t2", kind: "fact", text: "The person wants a note in the bar.", session_id: "abcdef1234567890", first_pos: 4, last_pos: 4, quote: "tell me in the bar", pass_id: "p1", created_at_ms: 1_700_000_000_001 },
            ],
            entries_total: 2,
            passes: [{ pass_id: "p1", at_ms: 1_700_000_000_002, chunks: 3, done: 2, failed: 1, held: 0, entries: 2, dropped: 1, input_tokens: 1200, output_tokens: 80, sessions: ["abcdef1234567890"] }],
            ...over,
        },
    };
}

function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void } {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>((r) => (resolve = r));
    return { promise, resolve };
}

beforeEach(() => {
    rpc.HistoryLayerCommand.mockReset().mockResolvedValue(reply());
    rpc.HistoryUndoPassCommand.mockReset().mockResolvedValue({ undone: 2 });
    rpc.SetConfigCommand.mockReset().mockResolvedValue(undefined);
    rpc.HistoryEntryLocationCommand.mockReset().mockResolvedValue({ zone: "", at_byte: 321 });
    openHistory.mockReset().mockResolvedValue(undefined);
});
afterEach(() => cleanup());

const texts = (selector: string) => Array.from(document.querySelectorAll(selector)).map((n) => n.textContent);

describe("Memory → History", () => {
    it("reads the first agent by name when it opens, and shows its entries with the quote and the link", async () => {
        render(() => <HistoryLayerManager />);
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalledWith({}, { agent_id: "b" }));
        await waitFor(() => expect(texts(".history-entry-text")).toEqual(["The pass is skipped on battery.", "The person wants a note in the bar."]));
        expect(texts(".history-quote")).toEqual(["skip it on battery", "tell me in the bar"]);
        expect(texts(".history-link")[0]).toBe("Messages 1–3 of conversation abcdef12");
        expect(texts(".history-link")[1]).toBe("Messages 5 of conversation abcdef12");
    });

    it("lists only the agents that are not templates", async () => {
        render(() => <HistoryLayerManager />);
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalled());
        const options = Array.from(document.querySelectorAll("select option")).map((o) => o.textContent);
        expect(options).toEqual(["Birch", "Elm"]);
    });

    it("reads another agent's history when it is picked", async () => {
        render(() => <HistoryLayerManager />);
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(1));
        fireEvent.change(document.querySelector("select")!, { target: { value: "a" } });
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenLastCalledWith({}, { agent_id: "a" }));
    });

    it("narrows the entries to a topic and back to all", async () => {
        render(() => <HistoryLayerManager />);
        await waitFor(() => expect(texts(".history-entry-text")).toHaveLength(2));
        fireEvent.click(document.querySelectorAll(".history-topic")[2]);
        expect(texts(".history-entry-text")).toEqual(["The person wants a note in the bar."]);
        fireEvent.click(screen.getByText("All topics"));
        expect(texts(".history-entry-text")).toHaveLength(2);
    });

    it("shows the passes that wrote the entries, with what failed", async () => {
        render(() => <HistoryLayerManager />);
        await waitFor(() => expect(texts(".history-pass")).toHaveLength(1));
        const line = texts(".history-pass")[0] ?? "";
        expect(line).toContain("2 of 3 parts read, 2 entries kept, 1 dropped");
        expect(line).toContain("1 failed");
    });

    it("undoes a pass only from the in-pane confirmation, then reads the layer again", async () => {
        render(() => <HistoryLayerManager />);
        fireEvent.click(await screen.findByText("Undo this pass"));
        expect(rpc.HistoryUndoPassCommand).not.toHaveBeenCalled();
        expect(screen.getByText("Undo this pass?")).toBeTruthy();
        expect(screen.getByText(/Nothing is deleted/)).toBeTruthy();
        const panel = document.querySelector(".ui-confirm-panel");
        expect(panel?.getAttribute("role")).toBe("group");
        expect(panel?.closest(".history-pass")).not.toBeNull();
        expect(document.querySelector('[role="dialog"]')).toBeNull();
        fireEvent.click(screen.getByText("Undo pass"));
        await waitFor(() => expect(rpc.HistoryUndoPassCommand).toHaveBeenCalledWith({}, { agent_id: "b", pass_id: "p1" }));
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(2));
        await waitFor(() => expect(document.querySelector(".ui-confirm-panel")).toBeNull());
    });

    it("keeps the undo question and its failure in the pass row, and Keep it cancels", async () => {
        render(() => <HistoryLayerManager />);
        fireEvent.click(await screen.findByText("Undo this pass"));
        fireEvent.click(screen.getByText("Keep it"));
        expect(document.querySelector(".ui-confirm-panel")).toBeNull();
        expect(rpc.HistoryUndoPassCommand).not.toHaveBeenCalled();
        rpc.HistoryUndoPassCommand.mockRejectedValue(new Error("history is locked"));
        fireEvent.click(screen.getByText("Undo this pass"));
        fireEvent.click(screen.getByText("Undo pass"));
        expect(await screen.findByText(/Could not undo the pass: history is locked/)).toBeTruthy();
        expect(document.querySelector(".ui-confirm-panel")).not.toBeNull();
        expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(1);
    });


    it("marks a pass the server already undid instead of offering undo again", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(
            reply({
                passes: [
                    {
                        pass_id: "p1",
                        at_ms: 1_700_000_000_002,
                        chunks: 3,
                        done: 2,
                        failed: 0,
                        held: 0,
                        entries: 2,
                        dropped: 0,
                        input_tokens: 1,
                        output_tokens: 1,
                        sessions: [],
                        undone: true,
                    },
                ],
            })
        );
        render(() => <HistoryLayerManager />);
        await screen.findByText("Undone");
        expect(screen.queryByText("Undo this pass")).toBeNull();
    });

    it("does not reload the old agent's history after a new agent is picked", async () => {
        const undo = deferred<{ undone: number }>();
        rpc.HistoryUndoPassCommand.mockReturnValue(undo.promise);
        render(() => <HistoryLayerManager />);
        fireEvent.click(await screen.findByText("Undo this pass"));
        fireEvent.click(screen.getByText("Undo pass"));
        await waitFor(() => expect(rpc.HistoryUndoPassCommand).toHaveBeenCalledWith({}, { agent_id: "b", pass_id: "p1" }));
        fireEvent.change(document.querySelector("select")!, { target: { value: "a" } });
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenLastCalledWith({}, { agent_id: "a" }));
        undo.resolve({ undone: 2 });
        await waitFor(() => expect(document.querySelector(".ui-confirm-panel")).toBeNull());
        expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(2);
        expect(rpc.HistoryLayerCommand).toHaveBeenLastCalledWith({}, { agent_id: "a" });
    });

    it("asks once, in the pane, when history is off, and turns it on without a window", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ history_on: false, entries: [], entries_total: 0, topics: [], passes: [] }));
        render(() => <HistoryLayerManager />);
        const turnOn = await screen.findByText("Turn on");
        expect(screen.getByText("Read conversations?")).toBeTruthy();
        fireEvent.click(turnOn);
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({}, { "dreams:history": true }));
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(2));
    });

    it("does not offer to turn it on while Dreams is off or the private route is missing, and says why", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ history_on: false, dreams_on: false, entries: [], entries_total: 0 }));
        const first = render(() => <HistoryLayerManager />);
        await screen.findByText(/Turn Dreams on in the Dreams section/);
        expect(screen.queryByText("Turn on")).toBeNull();
        first.unmount();
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ history_on: false, route_ready: false, entries: [], entries_total: 0 }));
        render(() => <HistoryLayerManager />);
        await screen.findByText(/private cloud route is not available/);
        expect(screen.queryByText("Turn on")).toBeNull();
    });

    it("says what it could not turn on, and keeps the question", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ history_on: false, entries: [], entries_total: 0 }));
        rpc.SetConfigCommand.mockRejectedValue(new Error("settings are read only"));
        render(() => <HistoryLayerManager />);
        fireEvent.click(await screen.findByText("Turn on"));
        await screen.findByText(/Could not turn it on/);
        expect(screen.getByText("Turn on")).toBeTruthy();
    });

    it("puts the question away on Not now, offers it again on request, and never turns anything on by itself", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ history_on: false, entries: [], entries_total: 0 }));
        render(() => <HistoryLayerManager />);
        fireEvent.click(await screen.findByText("Not now"));
        expect(screen.queryByText("Read conversations?")).toBeNull();
        fireEvent.click(screen.getByText("Turn on history…"));
        expect(await screen.findByText("Read conversations?")).toBeTruthy();
        expect(rpc.SetConfigCommand).not.toHaveBeenCalled();
    });

    it("says so when nothing has been written yet, and when the read fails", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ entries: [], entries_total: 0, topics: [], passes: [] }));
        const first = render(() => <HistoryLayerManager />);
        await screen.findByText(/Nothing here yet/);
        first.unmount();
        rpc.HistoryLayerCommand.mockRejectedValue(new Error("srv is away"));
        render(() => <HistoryLayerManager />);
        await screen.findByText(/Could not read the history/);
    });

    it("opens the entry's messages in the Agent History tab beside this pane", async () => {
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        const open = (await screen.findAllByRole("button", { name: "Open conversation" }))[0];
        fireEvent.click(open);
        await waitFor(() =>
            expect(rpc.HistoryEntryLocationCommand).toHaveBeenCalledWith(
                {},
                { definition_id: "b", session_id: "abcdef1234567890", first_pos: 0, last_pos: 2 }
            )
        );
        await waitFor(() =>
            expect(openHistory).toHaveBeenCalledWith({
                currentBlockId: "memory-pane-1",
                agentId: "b",
                provider: "claude",
                agentName: "Birch",
                at: expect.objectContaining({ at_byte: 321 }),
            })
        );
        expect(openHistory.mock.calls[0][0].at.zone).toBeUndefined();
    });

    it("ends on the entry clicked last when the first one's place is found after it", async () => {
        const found: ((at_byte: number) => void)[] = [];
        rpc.HistoryEntryLocationCommand.mockImplementation(() => new Promise((resolve) => found.push((at_byte) => resolve({ zone: "", at_byte }))));
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        const buttons = await screen.findAllByRole("button", { name: "Open conversation" });
        fireEvent.click(buttons[0]);
        fireEvent.click(buttons[1]);
        found[1](200);
        await waitFor(() => expect(openHistory).toHaveBeenCalledTimes(1));
        found[0](100);
        await waitFor(() => expect(buttons[0]).toBeEnabled());
        expect(openHistory.mock.calls.map((c) => c[0].at.at_byte)).toEqual([200]);
    });

    it("opens both entries when they are clicked in two panes", async () => {
        const found: ((at_byte: number) => void)[] = [];
        rpc.HistoryEntryLocationCommand.mockImplementation(() => new Promise((resolve) => found.push((at_byte) => resolve({ zone: "", at_byte }))));
        render(() => ["memory-pane-1", "memory-pane-2"].map((pane) => <HistoryLayerManager paneBlockId={pane} />));
        await waitFor(() => expect(screen.getAllByRole("button", { name: "Open conversation" })).toHaveLength(4));
        const buttons = screen.getAllByRole("button", { name: "Open conversation" });
        fireEvent.click(buttons[0]);
        fireEvent.click(buttons[2]);
        found[1](200);
        await waitFor(() => expect(openHistory).toHaveBeenCalledTimes(1));
        found[0](100);
        await waitFor(() => expect(buttons[0]).toBeEnabled());
        expect(openHistory.mock.calls.map((c) => [c[0].currentBlockId, c[0].at.at_byte])).toEqual([
            ["memory-pane-2", 200],
            ["memory-pane-1", 100],
        ]);
    });

    it("opens an entry from an archived conversation in its archive, and says when it cannot", async () => {
        rpc.HistoryEntryLocationCommand.mockResolvedValue({ zone: "agent:b:archive:1700000000000", at_byte: 42 });
        const first = render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        fireEvent.click((await screen.findAllByRole("button", { name: "Open conversation" }))[0]);
        await waitFor(() =>
            expect(openHistory).toHaveBeenCalledWith(expect.objectContaining({ at: expect.objectContaining({ at_byte: 42, zone: "agent:b:archive:1700000000000" }) }))
        );
        first.unmount();
        rpc.HistoryEntryLocationCommand.mockRejectedValue(new Error("that message range is not in the agent's record"));
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        fireEvent.click((await screen.findAllByRole("button", { name: "Open conversation" }))[0]);
        await screen.findByText(/Could not open the conversation/);
        expect(openHistory).toHaveBeenCalledTimes(1);
    });

    // The entries on screen are the answered agent's: the picker may already name another one, whose answer is on its way or failed.
    const elm = () => reply({ agent: { id: "a", name: "Elm" } });
    const birchOpened = () => expect.objectContaining({ agentId: "b", agentName: "Birch", provider: "claude" });
    const openFirst = async () => fireEvent.click((await screen.findAllByRole("button", { name: "Open conversation" }))[0]);
    const pickElm = async () => {
        fireEvent.change(document.querySelector("select")!, { target: { value: "a" } });
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenLastCalledWith({}, { agent_id: "a" }));
    };
    const expectBirchOpened = async () => {
        await waitFor(() => expect(openHistory).toHaveBeenCalledTimes(1));
        expect(rpc.HistoryEntryLocationCommand).toHaveBeenCalledWith({}, expect.objectContaining({ definition_id: "b" }));
        expect(openHistory).toHaveBeenCalledWith(birchOpened());
    };

    it("opens the conversation of the agent whose entries are shown while another agent's are still loading", async () => {
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        await screen.findAllByRole("button", { name: "Open conversation" });
        rpc.HistoryLayerCommand.mockReturnValue(new Promise(() => {}));
        await pickElm();
        await openFirst();
        await expectBirchOpened();
    });

    it("opens the conversation of the agent whose entries are shown after another agent's could not be read", async () => {
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        await screen.findAllByRole("button", { name: "Open conversation" });
        rpc.HistoryLayerCommand.mockRejectedValue(new Error("srv is away"));
        await pickElm();
        await screen.findByText(/Could not read the history/);
        await openFirst();
        await expectBirchOpened();
    });

    it("keeps the agent that was clicked when another agent's entries arrive before the place is found", async () => {
        const place = deferred<{ zone: string; at_byte: number }>();
        rpc.HistoryEntryLocationCommand.mockReturnValue(place.promise);
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        await openFirst();
        rpc.HistoryLayerCommand.mockResolvedValue(elm());
        await pickElm();
        await waitFor(() => expect((screen.getByRole("button", { name: "Refresh" }) as HTMLButtonElement).disabled).toBe(false));
        place.resolve({ zone: "", at_byte: 7 });
        await expectBirchOpened();
    });

    it("opens the picked agent's conversation once its own entries are shown", async () => {
        render(() => <HistoryLayerManager paneBlockId="memory-pane-1" />);
        await screen.findAllByRole("button", { name: "Open conversation" });
        rpc.HistoryLayerCommand.mockResolvedValue(reply({ agent: { id: "a", name: "Elm" }, entries_total: 9 }));
        await pickElm();
        await waitFor(() => expect(document.querySelector(".history-header")?.textContent).toContain("9"));
        await openFirst();
        await waitFor(() => expect(openHistory).toHaveBeenCalledWith(expect.objectContaining({ agentId: "a", agentName: "Elm", provider: "codex" })));
    });

    it("reads again on Refresh", async () => {
        render(() => <HistoryLayerManager />);
        await waitFor(() => expect(texts(".history-entry-text")).toHaveLength(2));
        fireEvent.click(screen.getByText("Refresh"));
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(2));
    });
});

describe("Memory → History: lessons", () => {
    const lessonsOff = (over: Record<string, unknown> = {}) => reply({ lessons_on: false, ...over });

    it("asks, once history is on, whether lessons may be written into the memory notes, and turns them on in the pane", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(lessonsOff());
        render(() => <HistoryLayerManager />);
        const turnOn = await screen.findByText("Turn on lessons");
        expect(screen.getByText("Write lessons into memory?")).toBeTruthy();
        fireEvent.click(turnOn);
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({}, { "dreams:lessons": true }));
        await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalledTimes(2));
        expect(rpc.SetConfigCommand).not.toHaveBeenCalledWith({}, { "dreams:history": true });
    });

    it("keeps the question in the part of the pane that scrolls, so a tall one at 260 px or 200% zoom can be read to its buttons", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(lessonsOff());
        render(() => <HistoryLayerManager />);
        const turnOn = await screen.findByText("Turn on lessons");
        expect(turnOn.closest(".ui-pane-scroll")).not.toBeNull();
    });

    it("does not ask while history is off, while Dreams or the route blocks it, or once lessons are on", async () => {
        const first = render(() => <HistoryLayerManager />);
        await screen.findByText("The pass is skipped on battery.");
        expect(screen.queryByText("Write lessons into memory?")).toBeNull();
        first.unmount();
        for (const over of [{ history_on: false }, { dreams_on: false }, { route_ready: false }]) {
            rpc.HistoryLayerCommand.mockResolvedValue(lessonsOff({ entries: [], entries_total: 0, ...over }));
            const view = render(() => <HistoryLayerManager />);
            await waitFor(() => expect(rpc.HistoryLayerCommand).toHaveBeenCalled());
            await screen.findByText(/Read conversations\?|cannot run yet/);
            expect(screen.queryByText("Write lessons into memory?")).toBeNull();
            view.unmount();
        }
    });

    it("says what it could not turn on, and keeps the question; Not now puts it away until asked again", async () => {
        rpc.HistoryLayerCommand.mockResolvedValue(lessonsOff());
        rpc.SetConfigCommand.mockRejectedValue(new Error("settings are read only"));
        render(() => <HistoryLayerManager />);
        fireEvent.click(await screen.findByText("Turn on lessons"));
        await screen.findByText(/Could not turn it on/);
        fireEvent.click(screen.getByText("Not now"));
        expect(screen.queryByText("Write lessons into memory?")).toBeNull();
        fireEvent.click(screen.getByText("Turn on lessons…"));
        expect(await screen.findByText("Write lessons into memory?")).toBeTruthy();
    });
});

describe("Memory → Dreams → History dream", () => {
    it("offers Open conversation on its entries, and opens it beside the pane it is in", async () => {
        rpc.DreamsListCommand.mockReset().mockResolvedValue({ dreams: [], second_model: false });
        const pane = {
            blockId: "memory-pane-1",
            meta: () => ({ "memory:section": "dreams", "memory:dreamsGroup": "history" }),
            setMeta: vi.fn(),
        } as unknown as SectionPaneModel<MemorySection>;
        render(() => <DreamsManager pane={pane} />);
        fireEvent.click((await screen.findAllByRole("button", { name: "Open conversation" }))[0]);
        await waitFor(() => expect(openHistory).toHaveBeenCalledWith(expect.objectContaining({ currentBlockId: "memory-pane-1", agentId: "b" })));
    });
});
