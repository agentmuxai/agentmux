// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory → Dreams: the record, newest first; one dream opens to what it proposes per file, and a ready dream is applied
// or rejected there, an applied one reverted. Opening a dream only reads.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    DreamsListCommand: vi.fn(),
    DreamGetCommand: vi.fn(),
    DreamApplyCommand: vi.fn(),
    DreamRejectCommand: vi.fn(),
    DreamRevertCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
    SetConfigCommand: vi.fn(),
    DreamNowCommand: vi.fn(),
    DreamAllPlanCommand: vi.fn(),
}));
const setting = vi.hoisted(() => ({ on: false, mode: undefined as string | undefined, reviewFirst: undefined as string[] | undefined }));
vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<object>()),
    getSettingsKeyAtom: (key: string) => () => (key === "dreams:enabled" ? setting.on : key === "dreams:mode" ? setting.mode : key === "dreams:reviewfirst" ? setting.reviewFirst : undefined),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}), muxEventSubscribe: vi.fn(() => () => {}) }));
vi.mock("./history-layer-manager", () => ({ HistoryLayerManager: (p: { embedded?: boolean }) => <div data-testid="history-layer-manager" data-embedded={String(!!p.embedded)} /> }));
vi.mock("./dream-metrics-manager", () => ({ DreamMetricsManager: (p: { embedded?: boolean }) => <div data-testid="dream-metrics-manager" data-embedded={String(!!p.embedded)} /> }));

import type { MemorySection } from "@/app/store/section-panes";
import type { SectionPaneModel } from "@/app/view/section-pane/section-pane";
import { DreamsManager } from "./dreams-manager";
import { REFRESH_MS, SECOND_MODEL_MS } from "./dreams-model";

function dream(over: Record<string, unknown> = {}) {
    return {
        id: "d1",
        memory_kind: "personal",
        agent_id: "agent-1",
        trigger_kind: "nightly",
        state: "ready",
        hold_reason: "",
        error: "",
        model: "",
        account_id: "",
        requested_by: "",
        read_set: "[]",
        caps_hit: "[]",
        input_tokens: 0,
        output_tokens: 0,
        cost_usd: 0,
        cost_known: false,
        created_at_ms: 1_700_000_000_000,
        started_at_ms: null,
        ended_at_ms: null,
        decided_at_ms: null,
        decided_by: "",
        ...over,
    };
}

function op(over: Record<string, unknown> = {}) {
    return {
        id: "o1",
        seq: 0,
        op: "rewrite",
        filename: "notes.md",
        merged_from: "[]",
        base_hash: "h",
        base_text: "keep\nold line",
        new_text: "keep\nnew line",
        reason: "the old line is stale",
        evidence: "[]",
        flags: "[]",
        applied_version_id: "",
        ...over,
    };
}

beforeEach(() => {
    Object.values(rpc).forEach((f) => f.mockReset().mockResolvedValue(undefined));
    setting.on = false;
    setting.mode = undefined;
    setting.reviewFirst = undefined;
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([
        { id: "agent-1", name: "Wren", slug: "wren", is_seeded: 0 },
        { id: "template-1", name: "Template", slug: "template", is_seeded: 1 },
    ]);
});
afterEach(() => cleanup());

describe("Memory → Dreams", () => {
    it("starts with Dreams off, and turning them on writes the setting and nothing else", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        const { container } = render(() => <DreamsManager />);
        await screen.findByText(/No dreams yet/);
        expect(container.querySelector(".dreams-switch-control")?.getAttribute("data-hover-tip")).toMatch(/Nothing is sent to a model/);
        const sw = screen.getByRole("switch", { name: "Dreams" });
        expect(sw.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(sw);
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({}, { "dreams:enabled": true }));
        expect(rpc.DreamNowCommand).not.toHaveBeenCalled();
    });

    it("shows Dreams on from the setting", async () => {
        setting.on = true;
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        const { container } = render(() => <DreamsManager />);
        await screen.findByRole("switch", { name: "Dreams" });
        expect(container.querySelector(".dreams-switch-control")?.getAttribute("data-hover-tip")).toMatch(/reads the agent's notes once/);
        expect(screen.getByRole("switch", { name: "Dreams" }).getAttribute("aria-checked")).toBe("true");
    });

    it("says why the switch could not be changed", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        rpc.SetConfigCommand.mockRejectedValue(new Error("the settings file is read-only"));
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("switch", { name: "Dreams" }));
        expect(await screen.findByText(/Couldn't change Dreams: the settings file is read-only/)).toBeTruthy();
    });

    it("asks for a dream of the chosen agent only, offers no template, and reads the list again", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        rpc.DreamNowCommand.mockResolvedValue({ id: "d9" });
        render(() => <DreamsManager />);
        const button = (await screen.findByRole("button", { name: "Dream now" })) as HTMLButtonElement;
        expect(button.disabled).toBe(true);
        const choose = screen.getByRole("combobox", { name: "Agent to dream" }) as HTMLSelectElement;
        expect(Array.from(choose.options).map((o) => o.textContent)).toEqual(["Choose an agent", "All agents", "Global Memory", "Wren"]);
        fireEvent.change(choose, { target: { value: "agent-1" } });
        fireEvent.click(button);
        await waitFor(() => expect(rpc.DreamNowCommand).toHaveBeenCalledWith({}, { agent_id: "agent-1" }));
        expect(await screen.findByText("Queued. It waits until Dreams are turned on.")).toBeTruthy();
        await waitFor(() => expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2));
    });

    it("asks for a dream of Global Memory with its own id", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        rpc.DreamNowCommand.mockResolvedValue({ id: "g9" });
        render(() => <DreamsManager />);
        const choose = (await screen.findByRole("combobox", { name: "Agent to dream" })) as HTMLSelectElement;
        fireEvent.change(choose, { target: { value: "global" } });
        fireEvent.click(screen.getByRole("button", { name: "Dream now" }));
        await waitFor(() => expect(rpc.DreamNowCommand).toHaveBeenCalledWith({}, { agent_id: "global" }));
    });

    it("reads the list again while a dream waits, until it is ready, and then stops", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
            rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "queued" })] });
            render(() => <DreamsManager />);
            expect(await screen.findByText("Queued")).toBeTruthy();
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(1);

            rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "ready" })] });
            vi.advanceTimersByTime(REFRESH_MS);
            expect(await screen.findByText("Ready for review")).toBeTruthy();
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2);

            vi.advanceTimersByTime(REFRESH_MS * 3);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2);
        } finally {
            vi.useRealTimers();
        }
    });

    it("reads an open dream the first page no longer holds by itself, and then stops", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
            rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "queued" })] });
            render(() => <DreamsManager />);
            expect(await screen.findByText("Queued")).toBeTruthy();

            // Newer dreams have pushed it out of the newest page.
            rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
            rpc.DreamGetCommand.mockResolvedValue({ dream: dream({ state: "ready" }), ops: [] });
            vi.advanceTimersByTime(REFRESH_MS);
            expect(await screen.findByText("Ready for review")).toBeTruthy();
            expect(rpc.DreamGetCommand).toHaveBeenCalledWith({}, { id: "d1" });

            vi.advanceTimersByTime(REFRESH_MS * 3);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2);
        } finally {
            vi.useRealTimers();
        }
    });

    it("does not read the list again on a timer when nothing waits", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
            rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "applied" })] });
            render(() => <DreamsManager />);
            expect(await screen.findByText("Applied")).toBeTruthy();
            vi.advanceTimersByTime(REFRESH_MS * 3);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(1);
        } finally {
            vi.useRealTimers();
        }
    });

    it("asks again whether a second model can check while no dream waits", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
            rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: false });
            render(() => <DreamsManager />);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(1);
            vi.advanceTimersByTime(SECOND_MODEL_MS);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2);
            expect(rpc.DreamsListCommand).toHaveBeenLastCalledWith({}, { limit: 1 });
        } finally {
            vi.useRealTimers();
        }
    });

    it("says a dream asked for with Dreams on starts within a minute, and why one is refused", async () => {
        setting.on = true;
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        rpc.DreamNowCommand.mockResolvedValueOnce({ id: "d9" }).mockRejectedValueOnce(new Error("a dream of this memory is already queued"));
        render(() => <DreamsManager />);
        const choose = (await screen.findByRole("combobox", { name: "Agent to dream" })) as HTMLSelectElement;
        fireEvent.change(choose, { target: { value: "agent-1" } });
        fireEvent.click(screen.getByRole("button", { name: "Dream now" }));
        expect(await screen.findByText("Queued. It starts within a minute.")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Dream now" }));
        expect(await screen.findByText(/Couldn't start a dream: a dream of this memory is already queued/)).toBeTruthy();
        expect(screen.queryByText("Queued. It starts within a minute.")).toBeNull();
    });

    it("says so when there are no dreams", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        render(() => <DreamsManager />);
        expect(await screen.findByText(/No dreams yet/)).toBeTruthy();
    });

    it("lists each dream with whose memory, what started it and its state", async () => {
        rpc.DreamsListCommand.mockResolvedValue({
            dreams: [
                dream(),
                dream({ id: "d2", memory_kind: "global", agent_id: "", trigger_kind: "built_up", state: "held", hold_reason: "typing" }),
                dream({ id: "d3", state: "applied", input_tokens: 4000, output_tokens: 300, cost_known: true, cost_usd: 0.0043 }),
            ],
        });
        render(() => <DreamsManager />);
        expect((await screen.findAllByText("Wren", { selector: ".dreams-row-whose" })).length).toBe(2);
        expect(screen.getByText("Global Memory", { selector: ".dreams-row-whose" })).toBeTruthy();
        expect(screen.getByText("Ready for review")).toBeTruthy();
        expect(screen.getByText("Memory built up")).toBeTruthy();
        expect(screen.getByText("Held: you were typing")).toBeTruthy();
        expect(screen.getByText("$0.0043")).toBeTruthy();
        expect(rpc.DreamsListCommand).toHaveBeenCalledWith({}, { limit: 50 });
    });

    it("names the agent that started a pass, and says you only when you did", async () => {
        rpc.DreamsListCommand.mockResolvedValue({
            dreams: [
                dream({ trigger_kind: "person", requested_by: "all:korp@1700000000000" }),
                dream({ id: "d2", trigger_kind: "person", requested_by: "all:person@1700000000000" }),
            ],
        });
        render(() => <DreamsManager />);
        expect(await screen.findByText("Started by korp", { selector: ".dreams-row-trigger" })).toBeTruthy();
        expect(screen.getByText("Started by you", { selector: ".dreams-row-trigger" })).toBeTruthy();
    });

    it("shows why srv skipped a pass, and a hold reason it does not know as it was recorded", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "held", hold_reason: "skipped: the account is signed out" })] });
        render(() => <DreamsManager />);
        expect(await screen.findByText("Held: the account is signed out")).toBeTruthy();
        cleanup();
    });

    it("shows a hold reason it does not know as it was recorded", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "held", hold_reason: "waiting for the moon" })] });
        render(() => <DreamsManager />);
        expect(await screen.findByText("waiting for the moon")).toBeTruthy();
    });

    it("opens a dream to its proposals with the change drawn, and decides nothing by itself", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream()] });
        rpc.DreamGetCommand.mockResolvedValue({ dream: dream(), ops: [op({ flags: '["unsupported"]' })] });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: /Wren/ }));
        expect(await screen.findByText("notes.md")).toBeTruthy();
        expect(screen.getByText("the old line is stale")).toBeTruthy();
        expect(screen.getByText("unsupported")).toBeTruthy();
        expect(screen.getByText("- old line")).toBeTruthy();
        expect(screen.getByText("+ new line")).toBeTruthy();
        expect(rpc.DreamGetCommand).toHaveBeenCalledWith({}, { id: "d1" });
        const called = Object.keys(rpc).filter((k) => rpc[k as keyof typeof rpc].mock.calls.length > 0);
        expect(called.sort()).toEqual(["DreamAllPlanCommand", "DreamGetCommand", "DreamsListCommand", "ListAgentDefinitionsCommand"]);
    });

    it("says once that every change of an applied dream was dropped, also when it is open", async () => {
        const dropped = dream({ state: "applied", caps_hit: JSON.stringify(["every proposed change was dropped"]) });
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [dropped] });
        rpc.DreamGetCommand.mockResolvedValue({ dream: dropped, ops: [] });
        const { container } = render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: /Wren/ }));
        await waitFor(() => expect(rpc.DreamGetCommand).toHaveBeenCalled());
        await waitFor(() => expect(container.querySelector(".dreams-detail")).toBeTruthy());
        expect(screen.getAllByText(/Every change it proposed was dropped/)).toHaveLength(1);
        expect(container.querySelector(".dreams-detail-none")).toBeNull();
    });

    it("loads the next page from the last dream's time and id", async () => {
        const full = Array.from({ length: 50 }, (_, i) => dream({ id: `d${i}`, created_at_ms: 1000 - i }));
        rpc.DreamsListCommand
            .mockResolvedValueOnce({ dreams: full })
            .mockResolvedValueOnce({ dreams: [dream({ id: "last", created_at_ms: 1 })] });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
        await waitFor(() => expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2));
        expect(rpc.DreamsListCommand).toHaveBeenLastCalledWith({}, { limit: 50, before_ms: 951, before_id: "d49" });
        await waitFor(() => expect(screen.queryByRole("button", { name: "Load more" })).toBeNull());
    });

    it("says why the record could not be read", async () => {
        rpc.DreamsListCommand.mockRejectedValue(new Error("FORBIDDEN: only the person reads the record"));
        render(() => <DreamsManager />);
        expect(await screen.findByText(/FORBIDDEN: only the person reads the record/)).toBeTruthy();
    });

    async function open(d: Record<string, unknown>, ops = [op()]) {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [d] });
        rpc.DreamGetCommand.mockResolvedValue({ dream: d, ops });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: /Wren|Global/ }));
        await screen.findByText("notes.md");
    }

    it("applies a ready dream, moves its row to Applied and reads the dream again", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockResolvedValue({ state: "applied", steps: 1, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        await waitFor(() => expect(rpc.DreamApplyCommand).toHaveBeenCalledWith({}, { id: "d1" }));
        expect(await screen.findByText("Applied")).toBeTruthy();
        await waitFor(() => expect(rpc.DreamGetCommand).toHaveBeenCalledTimes(2));
        expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
        expect(screen.getByRole("button", { name: "Revert" })).toBeTruthy();
    });

    it("rejects a ready dream, and reverts an applied one", async () => {
        await open(dream());
        rpc.DreamRejectCommand.mockResolvedValue({ state: "rejected", steps: 0, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Reject" }));
        await waitFor(() => expect(rpc.DreamRejectCommand).toHaveBeenCalledWith({}, { id: "d1" }));
        expect(await screen.findByText("Rejected")).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
        cleanup();
        await open(dream({ state: "applied" }));
        rpc.DreamRevertCommand.mockResolvedValue({ state: "reverted", steps: 1, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Revert" }));
        await waitFor(() => expect(rpc.DreamRevertCommand).toHaveBeenCalledWith({}, { id: "d1" }));
        expect(await screen.findByText("Reverted")).toBeTruthy();
    });

    it("names the files that stopped an apply and leaves the dream as it was", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockResolvedValue({ state: "ready", steps: 0, stale: ["notes.md", "b.md"] });
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        expect(await screen.findByText(/Nothing was changed.*notes.md, b.md/)).toBeTruthy();
        expect(screen.getByText("Ready for review")).toBeTruthy();
        expect(screen.getByRole("button", { name: "Apply" })).toBeTruthy();
    });

    it("says why a decision failed", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockRejectedValue(new Error("dream.apply: the dream is held, not ready for review"));
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        expect(await screen.findByText(/Couldn't apply this dream: dream.apply: the dream is held/)).toBeTruthy();
    });

    it("offers a Global Memory dream Apply and Reject like any other, and a held or failed dream nothing", async () => {
        await open(dream({ memory_kind: "global", agent_id: "" }));
        expect(screen.getByRole("button", { name: "Reject" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Apply" })).toBeTruthy();
        cleanup();
        await open(dream({ state: "held", hold_reason: "typing" }));
        expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
    });

    it("says so when the dream cannot be read again after a decision", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockResolvedValue({ state: "applied", steps: 1, stale: [] });
        rpc.DreamGetCommand.mockRejectedValueOnce(new Error("store: busy"));
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        expect(await screen.findByText(/Couldn't load the Dreams record: store: busy/)).toBeTruthy();
        expect(screen.getByText("Applied")).toBeTruthy();
    });
});

describe("Memory → Dreams: checks and one operation at a time", () => {
    async function open(d: Record<string, unknown>, ops: Record<string, unknown>[]) {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [d] });
        rpc.DreamGetCommand.mockResolvedValue({ dream: d, ops });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: /Wren|Global/ }));
        await screen.findByText("notes.md");
    }
    // A button is disabled while the call that opened the panel is being finished.
    const enabled = (name: string) => waitFor(() => expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(false));
    const checked = (over: Record<string, unknown> = {}) =>
        op({
            check: "approved",
            check_by: "",
            check_why: "",
            check_problems: "[]",
            checker_model: "gpt-oss-120b",
            undone: false,
            ...over,
        });

    it("shows what the checker said of an operation: the verdict, who refused it, why, and the problem with its quote", async () => {
        const problems = JSON.stringify([{ kind: "dropped_current_fact", quote: "the old line", checked: true, note: "still true" }]);
        await open(dream({ state: "refused", error: "no operation passed the checks" }), [
            checked({ check: "refused", check_by: "checker", check_why: "the checker rejected it", check_problems: problems }),
        ]);
        expect(screen.getAllByText("Refused").length).toBe(2); // the dream's state and the operation's verdict
        expect(screen.getByText("by the second model")).toBeTruthy();
        expect(screen.getByText("checked by gpt-oss-120b")).toBeTruthy();
        expect(screen.getByText("the checker rejected it")).toBeTruthy();
        expect(screen.getByText("dropped_current_fact")).toBeTruthy();
        expect(screen.getByText("the old line")).toBeTruthy();
        expect(screen.queryByText("(this quote is not in the notes)")).toBeNull();
    });

    it("says when the checker's quote is not in the notes", async () => {
        const problems = JSON.stringify([{ kind: "other", quote: "made up words", checked: false, note: "n" }]);
        await open(dream({ state: "ready" }), [checked({ check: "refused", check_by: "checker", check_problems: problems })]);
        expect(screen.getByText("(this quote is not in the notes)")).toBeTruthy();
    });

    it("shows a dream no check read (v1's) with no verdict", async () => {
        await open(dream({ state: "applied" }), [op({ applied_version_id: "v1" })]);
        expect(screen.queryByText(/checked by/)).toBeNull();
        expect(screen.queryByText("Approved")).toBeNull();
    });

    it("undoes one applied operation and reads the dream again", async () => {
        await open(dream({ state: "partly_applied" }), [checked({ applied_version_id: "v1" })]);
        expect(screen.getByText("Partly applied")).toBeTruthy();
        rpc.DreamRevertCommand.mockResolvedValue({ state: "partly_applied", steps: 1, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        await waitFor(() => expect(rpc.DreamRevertCommand).toHaveBeenCalledWith({}, { id: "d1", op_id: "o1" }));
        await waitFor(() => expect(rpc.DreamGetCommand).toHaveBeenCalledTimes(2));
    });

    it("offers no undo for an operation already undone, and marks it", async () => {
        await open(dream({ state: "applied" }), [checked({ applied_version_id: "v1", undone: true })]);
        expect(screen.getByText("Undone")).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    });

    it("shows what a restore would write when an undo stops at an edited file, and writes it only when chosen", async () => {
        await open(dream({ state: "applied" }), [checked({ applied_version_id: "v1" })]);
        rpc.DreamRevertCommand.mockResolvedValueOnce({
            state: "applied",
            steps: 0,
            stale: ["notes.md"],
            restore_plan: [
                { file: "notes.md", current: "edited by hand", restored: "what the pass read" },
                { file: "new.md", current: "added by the pass", restored: null },
            ],
        });
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        expect(await screen.findByText(/edited after the dream: notes.md/)).toBeTruthy();
        // Each file it changes is shown against what it holds now, not what the pass wrote.
        expect(screen.getByText(/edited by hand/)).toBeTruthy();
        expect(screen.getByText(/what the pass read/)).toBeTruthy();
        expect(screen.getByText("new.md: restoring removes this file")).toBeTruthy();
        expect(rpc.DreamRevertCommand).toHaveBeenCalledTimes(1);
        rpc.DreamRevertCommand.mockResolvedValueOnce({ state: "applied", steps: 1, stale: [] });
        await enabled("Restore as a new version");
        fireEvent.click(screen.getByRole("button", { name: "Restore as a new version" }));
        await waitFor(() => expect(rpc.DreamRevertCommand).toHaveBeenLastCalledWith({}, { id: "d1", op_id: "o1", restore: true }));
        await waitFor(() => expect(screen.queryByText(/edited after the dream/)).toBeNull());
    });

    it("lets the person cancel a restore", async () => {
        await open(dream({ state: "applied" }), [checked({ applied_version_id: "v1" })]);
        rpc.DreamRevertCommand.mockResolvedValueOnce({ state: "applied", steps: 0, stale: ["notes.md"] });
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        await screen.findByRole("button", { name: "Cancel" });
        await enabled("Cancel");
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByText(/edited after the dream/)).toBeNull();
        expect(rpc.DreamRevertCommand).toHaveBeenCalledTimes(1);
    });

    it("applies a refused operation anyway, by its id", async () => {
        await open(dream({ state: "partly_applied" }), [checked({ check: "refused", check_by: "checker", check_why: "no" })]);
        rpc.DreamApplyCommand.mockResolvedValue({ state: "partly_applied", steps: 1, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Apply anyway" }));
        await waitFor(() => expect(rpc.DreamApplyCommand).toHaveBeenCalledWith({}, { id: "d1", op_id: "o1" }));
    });

    it("says nothing was applied, and offers no restore, when a file stops an apply anyway", async () => {
        await open(dream({ state: "partly_applied" }), [checked({ check: "refused", check_by: "checker", check_why: "no" })]);
        rpc.DreamApplyCommand.mockResolvedValue({ state: "partly_applied", steps: 0, stale: ["notes.md"] });
        fireEvent.click(screen.getByRole("button", { name: "Apply anyway" }));
        expect(await screen.findByText(/Nothing was changed\. These files are not as the dream found them: notes\.md/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Restore as a new version" })).toBeNull();
    });

    it("offers apply anyway on a ready dream only when every operation was refused", async () => {
        await open(dream({ state: "ready" }), [checked({ check: "refused", check_by: "checker", check_why: "no" })]);
        expect(screen.getByRole("button", { name: "Apply anyway" })).toBeTruthy();
        cleanup();
        await open(dream({ state: "ready" }), [checked({ check: "refused", check_by: "checker", check_why: "no" }), checked({ id: "o2", filename: "other.md" })]);
        expect(screen.queryByRole("button", { name: "Apply anyway" })).toBeNull();
    });

    it("offers a refused dream no whole-dream decision, and a partly applied one a revert", async () => {
        await open(dream({ state: "refused" }), [checked({ check: "refused", check_by: "rule", check_why: "x" })]);
        expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Revert" })).toBeNull();
        cleanup();
        await open(dream({ state: "partly_applied" }), [checked({ applied_version_id: "v1" })]);
        expect(screen.getByRole("button", { name: "Revert" })).toBeTruthy();
    });

    it("says why an operation could not be undone", async () => {
        await open(dream({ state: "applied" }), [checked({ applied_version_id: "v1" })]);
        rpc.DreamRevertCommand.mockRejectedValue(new Error("dream.undo: the operation was undone already"));
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        expect(await screen.findByText(/Couldn't undo this dream: dream.undo: the operation was undone already/)).toBeTruthy();
    });

    it("keeps reading the list while a dream is being checked", async () => {
        vi.useFakeTimers();
        try {
            rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "checking" })] });
            render(() => <DreamsManager />);
            await vi.advanceTimersByTimeAsync(0);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(1);
            await vi.advanceTimersByTimeAsync(REFRESH_MS);
            expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("Memory → Dreams: how a dream is applied", () => {
    it("writes the mode the person chooses", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        render(() => <DreamsManager />);
        const select = await screen.findByRole("combobox", { name: "How a dream is applied" });
        fireEvent.change(select, { target: { value: "autonomous" } });
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({}, { "dreams:mode": "autonomous" }));
        fireEvent.change(select, { target: { value: "off" } });
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenLastCalledWith({}, { "dreams:mode": "off" }));
    });

    it("shows a mode the person has not chosen as applying on its own where a second model can check, and says why when none can", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        render(() => <DreamsManager />);
        const select = (await screen.findByRole("combobox", { name: "How a dream is applied" })) as HTMLSelectElement;
        await waitFor(() => expect(select.value).toBe("autonomous"));
        expect(screen.queryByText(/No second model to check dreams/)).toBeNull();
        cleanup();
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: false });
        render(() => <DreamsManager />);
        const waiting = (await screen.findByRole("combobox", { name: "How a dream is applied" })) as HTMLSelectElement;
        expect(await screen.findByText(/No second model to check dreams\. Connect AgentMux Cloud/)).toBeTruthy();
        expect(waiting.value).toBe("off");
    });

    it("keeps a mode the person chose whatever a second model can do, and says nothing about one for off", async () => {
        setting.mode = "off";
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: false });
        render(() => <DreamsManager />);
        const select = (await screen.findByRole("combobox", { name: "How a dream is applied" })) as HTMLSelectElement;
        await waitFor(() => expect(select.value).toBe("off"));
        expect(screen.queryByText(/No second model to check dreams/)).toBeNull();
        cleanup();
        setting.mode = "review";
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        render(() => <DreamsManager />);
        const review = (await screen.findByRole("combobox", { name: "How a dream is applied" })) as HTMLSelectElement;
        await waitFor(() => expect(review.value).toBe("review"));
    });

    it("says what each mode does with the notes in the row's tooltip", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        const { container } = render(() => <DreamsManager />);
        await screen.findByRole("combobox", { name: "How a dream is applied" });
        expect(container.querySelector(".dreams-mode-control")).toHaveAttribute(
            "data-hover-tip",
            "A dream waits for you to apply it. No second model reads it."
        );
    });
});

describe("Memory → Dreams: one compact tab with collapsible groups", () => {
    it("puts the switch and mode in the top row, a one-line explainer below, then Passes, History dream and Metrics", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        const { container } = render(() => <DreamsManager />);
        const top = container.querySelector(".dreams-top-row")!;
        expect(top.contains(screen.getByRole("switch", { name: "Dreams" }))).toBe(true);
        expect(top.contains(screen.getByRole("combobox", { name: "How a dream is applied" }))).toBe(true);
        expect(container.querySelector(".dreams-explainer")).toHaveTextContent("Compact shortens what the agent is working with now. Dream tidies what it remembers. Prune clears old saved conversation to free space.");
        expect(screen.getByRole("button", { name: /^Passes/ })).toHaveAttribute("aria-expanded", "true");
        expect(screen.getByRole("button", { name: "History dream" })).toHaveAttribute("aria-expanded", "false");
        expect(screen.getByRole("button", { name: "Metrics" })).toHaveAttribute("aria-expanded", "false");
        expect(screen.queryByTestId("history-layer-manager")).toBeNull();
        expect(screen.queryByTestId("dream-metrics-manager")).toBeNull();
    });

    it("mounts the History dream and Metrics groups when opened, and keeps them while folded", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        render(() => <DreamsManager />);
        fireEvent.click(screen.getByRole("button", { name: "History dream" }));
        expect(screen.getByTestId("history-layer-manager")).toHaveAttribute("data-embedded", "true");
        fireEvent.click(screen.getByRole("button", { name: "Metrics" }));
        expect(screen.getByTestId("dream-metrics-manager")).toHaveAttribute("data-embedded", "true");
        fireEvent.click(screen.getByRole("button", { name: "History dream" }));
        expect(screen.getByRole("button", { name: "History dream" })).toHaveAttribute("aria-expanded", "false");
        expect(screen.getByTestId("history-layer-manager")).toBeTruthy();
    });

    it("opens Dreams at the group the pane meta asks for, and clears the group ask", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        const setMeta = vi.fn();
        const pane = {
            meta: () => ({ "memory:section": "dreams", "memory:dreamsGroup": "metrics" }),
            setMeta,
        } as unknown as SectionPaneModel<MemorySection>;
        render(() => <DreamsManager pane={pane} />);
        expect(screen.getByTestId("dream-metrics-manager")).toHaveAttribute("data-embedded", "true");
        expect(screen.getByRole("button", { name: "Metrics" })).toHaveAttribute("aria-expanded", "true");
        expect(screen.getByRole("button", { name: /^Passes/ })).toHaveAttribute("aria-expanded", "false");
        expect(setMeta).toHaveBeenCalledWith({ "memory:dreamsGroup": null });
    });

    it("opens the History dream group when the pane still carries the old history section id", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        const pane = {
            meta: () => ({ "memory:section": "history" }),
            setMeta: vi.fn(),
        } as unknown as SectionPaneModel<MemorySection>;
        render(() => <DreamsManager pane={pane} />);
        expect(screen.getByTestId("history-layer-manager")).toHaveAttribute("data-embedded", "true");
        expect(screen.getByRole("button", { name: "History dream" })).toHaveAttribute("aria-expanded", "true");
    });
});

describe("Memory → Dreams: an agent put back on review first", () => {
    const row = () => screen.findByRole("combobox", { name: "Agent to hold back" });

    it("is offered only while dreams apply on their own", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        render(() => <DreamsManager />);
        expect(await row()).toBeTruthy();
        cleanup();
        for (const mode of ["off", "review"]) {
            setting.mode = mode;
            render(() => <DreamsManager />);
            await screen.findByRole("combobox", { name: "How a dream is applied" });
            expect(screen.queryByRole("combobox", { name: "Agent to hold back" })).toBeNull();
            cleanup();
        }
        setting.mode = undefined;
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: false });
        render(() => <DreamsManager />);
        await screen.findByRole("combobox", { name: "How a dream is applied" });
        expect(screen.queryByRole("combobox", { name: "Agent to hold back" })).toBeNull();
    });

    it("keeps the controls in the part of the pane that scrolls, so they and the list can be reached at 260 px or 200% zoom", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        render(() => <DreamsManager />);
        const select = await screen.findByRole("combobox", { name: "How a dream is applied" });
        expect(select.closest(".ui-pane-scroll")).not.toBeNull();
        expect((await row()).closest(".ui-pane-scroll")).not.toBeNull();
    });

    it("puts an agent on the list and takes it off again, keeping the others, and lists only agents (never a template)", async () => {
        setting.reviewFirst = ["agent-9"];
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        render(() => <DreamsManager />);
        const select = (await row()) as HTMLSelectElement;
        expect(Array.from(select.options).map((o) => o.textContent)).toEqual(["Hold back one agent", "Wren"]);
        expect(screen.queryByRole("switch", { name: "Wait for me on this agent" })).toBeNull();
        fireEvent.change(select, { target: { value: "agent-1" } });
        const on = await screen.findByRole("switch", { name: "Wait for me on this agent" });
        fireEvent.click(on);
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({}, { "dreams:reviewfirst": ["agent-9", "agent-1"] }));
    });

    it("shows an agent on the list as waiting for the person, and turning it off writes the list without it", async () => {
        setting.reviewFirst = ["agent-1", "agent-9"];
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        render(() => <DreamsManager />);
        const select = (await row()) as HTMLSelectElement;
        expect(Array.from(select.options).map((o) => o.textContent)).toEqual(["Hold back one agent", "Wren (waits for me)"]);
        fireEvent.change(select, { target: { value: "agent-1" } });
        const on = (await screen.findByRole("switch", { name: "Wait for me on this agent" })) as HTMLElement;
        expect(on.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(on);
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({}, { "dreams:reviewfirst": ["agent-9"] }));
    });

    it("says why when the list could not be written", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [], second_model: true });
        rpc.SetConfigCommand.mockRejectedValue(new Error("no disk"));
        render(() => <DreamsManager />);
        fireEvent.change((await row()) as HTMLSelectElement, { target: { value: "agent-1" } });
        fireEvent.click(await screen.findByRole("switch", { name: "Wait for me on this agent" }));
        expect(await screen.findByText("Couldn't change it: no disk")).toBeTruthy();
    });
});
