// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Memory → Personal: the agent card grid and its drill-in.
 * docs/specs/SPEC_ARMORY_PERSONAL_MEMORY_AGENT_BLOCKS_2026_09_01.md.
 *
 * The load-bearing case here is the four-state count: an agent whose
 * `agent:memory:list` REJECTS must render differently from one that returns
 * zero files. `memory_dir_for_agent` fails with a hard HTTP 500 (not an empty
 * list) when the memory dir can't be resolved, which is how every
 * blank-`working_directory` agent failed before #2901 — folding that into
 * "No memories yet" would hide the next occurrence of that bug class.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { AgentDefinition, NativeMemoryFileMeta } from "@/app/store/rpc-api";

function cardTitlesInOrder(container: HTMLElement): string[] {
    return Array.from(container.querySelectorAll(".memory-agent-card-title")).map((el) => el.textContent ?? "");
}

/** Filenames currently rendered as tiles in the file grid, in DOM order.
 *  The tile grid replaced the file `<select>` on 2026-09-04, so this is the
 *  successor to the old `select.querySelectorAll("option")` assertions. */
function fileTileNames(): string[] {
    return Array.from(document.querySelectorAll<HTMLElement>(".memory-file-card")).map(
        (el) => el.getAttribute("data-filename") ?? ""
    );
}

/** Drill into one file's version history by clicking its tile — the
 *  successor to `fireEvent.change(select, ...)`. Waits for the tile to exist
 *  first, since the file grid only paints once agent:memory:list resolves. */
async function openFile(filename: string): Promise<void> {
    const tile = await waitFor(() => {
        const el = document.querySelector<HTMLElement>(`.memory-file-card[data-filename="${filename}"]`);
        if (!el) throw new Error(`no file tile for ${filename}`);
        return el;
    });
    fireEvent.click(tile);
}

const listAgentDefinitionsMock = vi.fn();
const nativeMemoryListMock = vi.fn();
const nativeMemoryWriteMock = vi.fn();
/** `memory:launchcost`; rejects unless a test gives a cost. */
const launchCostMock = vi.fn();

// SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md's own tests drive
// `agent:memory:changed:{id}` events through this hub, same pattern as
// bundle-skill-model.test.ts's own muxEventSubscribe mock — extended here to
// accept the VARIADIC multi-subscription call NativeMemoryManager makes
// (one subscription per grid agent in a single muxEventSubscribe(...) call,
// not bundle-skill-model.ts's single-subscription shape).
const mpsHub = vi.hoisted(() => ({
    handlers: new Map<string, (e: unknown) => void>(),
}));

vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = {
        muxEventSubscribe: vi.fn((...subs: Array<{ eventType: string; handler: (e: unknown) => void }>) => {
            for (const sub of subs) mpsHub.handlers.set(sub.eventType, sub.handler);
            return () => {
                for (const sub of subs) mpsHub.handlers.delete(sub.eventType);
            };
        }),
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});

const reconnectHandlers = vi.hoisted(() => [] as Array<() => void>);
vi.mock("@/app/store/ws", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/ws")>()),
    addWSReconnectHandler: (h: () => void) => reconnectHandlers.push(h),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListAgentDefinitionsCommand: (...args: unknown[]) => listAgentDefinitionsMock(...args),
        NativeMemoryListCommand: (...args: unknown[]) => nativeMemoryListMock(...args),
        NativeMemoryWriteFileCommand: (...args: unknown[]) => nativeMemoryWriteMock(...args),
        // The "earlier memory" panel above the file grid: nothing to offer.
        NativeMemoryAdoptionListCommand: () => Promise.resolve({ list: null }),
        NativeMemoryClaimsCommand: () => Promise.resolve({ list_id: "l", agent_uid: "a", folders: [] }),
        MemoryLaunchCostCommand: (...args: unknown[]) => launchCostMock(...args),
        AgentOpenPanesCommand: () => Promise.resolve({ panes: [] }),
    },
}));

// The full view (NativeMemoryFileView) does its own RPC work on mount and is
// covered by its own tests; this suite is about navigation and the grid.
// `historyPanelMountCount` increments once per MOUNT (a Solid component's own
// function body runs once at creation, not per-render); the mock also renders
// the `refreshNonce` it was handed and captures `onDirtyChange`, so the
// reactive tests can tell an in-place refresh (same mount, nonce bumped —
// the 2026-09-24 behaviour that keeps an open draft alive) from a remount.
let historyPanelMountCount = 0;
let reportDirty: ((dirty: boolean) => void) | undefined;
vi.mock("@/app/store/ui-pref", async () => (await import("@/app/store/ui-pref-test-utils")).fakeUiPref());
import * as uiPrefs from "@/app/store/ui-pref";
const fakePrefs = uiPrefs as unknown as ReturnType<typeof import("@/app/store/ui-pref-test-utils").fakeUiPref>;
vi.mock("./NativeMemoryFileView", () => ({
    NativeMemoryFileView: (props: {
        agentId: string;
        filename: string;
        refreshNonce: () => number;
        onDirtyChange?: (dirty: boolean) => void;
    }) => {
        historyPanelMountCount++;
        reportDirty = props.onDirtyChange;
        return (
            <div data-testid="history-panel" data-refresh-nonce={String(props.refreshNonce())}>
                {`${props.agentId}:${props.filename}`}
            </div>
        );
    },
}));

import { fileMetaLabel, formatFileAge } from "./MemoryFileCard";
import { claimPaneFocus } from "@/util/link-focus";
import { NativeMemoryManager } from "./native-memory-manager";
import { createSignal } from "solid-js";
import { makeTestHostApi } from "@/app/host/test-host";

function agent(id: string, name: string): AgentDefinition {
    return { id, name, slug: id, provider: "claude" } as AgentDefinition;
}

afterEach(() => {
    cleanup();
});

beforeEach(() => {
    window.api = makeTestHostApi();
    listAgentDefinitionsMock.mockReset();
    nativeMemoryListMock.mockReset();
    nativeMemoryWriteMock.mockReset().mockResolvedValue({});
    launchCostMock.mockReset();
    launchCostMock.mockRejectedValue(new Error("no srv"));
    listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Manoz"), agent("a2", "AgentY")]);
    nativeMemoryListMock.mockResolvedValue({ files: [] });
    localStorage.clear();
    fakePrefs.resetSettingPrefsForTests();
    mpsHub.handlers.clear();
    historyPanelMountCount = 0;
    reportDirty = undefined;
});

describe("NativeMemoryManager — agent grid", () => {
    test("renders one card per agent definition", async () => {
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText("Manoz")).toBeInTheDocument();
        expect(await screen.findByText("AgentY")).toBeInTheDocument();
    });

    test("shows a per-agent file count", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1"
                ? Promise.resolve({ files: [{ filename: "MEMORY.md" }, { filename: "b.md" }] })
                : Promise.resolve({ files: [{ filename: "only.md" }] })
        );
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText(/· 2 files$/)).toBeInTheDocument();
        // Singular, not "1 files".
        expect(await screen.findByText(/· 1 file$/)).toBeInTheDocument();
    });

    test("an agent with no memories reads as empty, not as an error", async () => {
        render(() => <NativeMemoryManager />);
        const empties = await screen.findAllByText("No memories yet");
        expect(empties).toHaveLength(2);
        expect(screen.queryByText("Couldn't read memories")).toBeNull();
    });

    // The regression guard this whole grid design hinges on.
    test("a rejected count renders as an ERROR, distinctly from zero files", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1"
                ? Promise.reject(new Error("memory: agent manoz has no working directory"))
                : Promise.resolve({ files: [] })
        );
        render(() => <NativeMemoryManager />);

        // The failing agent says so...
        expect(await screen.findByText("Couldn't read memories")).toBeInTheDocument();
        // ...and the genuinely-empty one still reads as empty — the two are
        // never collapsed into the same message.
        expect(await screen.findByText("No memories yet")).toBeInTheDocument();
    });

    // Codex P2, PR #2917: useAgentDefinitions returns [] both while the first
    // ListAgentDefinitions is in flight AND when there genuinely are none.
    // Without consuming its `loading` accessor the grid flashed "No agents
    // defined yet" on every mount.
    test("shows a loading state, not a false empty state, before agents resolve", async () => {
        let resolveAgents!: (v: AgentDefinition[]) => void;
        listAgentDefinitionsMock.mockReturnValue(
            new Promise<AgentDefinition[]>((r) => {
                resolveAgents = r;
            })
        );
        render(() => <NativeMemoryManager />);

        expect(await screen.findByText("Loading agents…")).toBeInTheDocument();
        expect(screen.queryByText("No agents defined yet.")).toBeNull();

        resolveAgents([agent("a1", "Manoz")]);
        expect(await screen.findByText("Manoz")).toBeInTheDocument();
    });

    test("still reports a genuinely empty agent list once loading settles", async () => {
        listAgentDefinitionsMock.mockResolvedValue([]);
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText("No agents defined yet.")).toBeInTheDocument();
    });

    test("one failing agent does not blank its siblings", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1"
                ? Promise.reject(new Error("boom"))
                : Promise.resolve({ files: [{ filename: "only.md" }] })
        );
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText("Couldn't read memories")).toBeInTheDocument();
        expect(await screen.findByText(/· 1 file$/)).toBeInTheDocument();
    });
});

// docs/specs/SPEC_ARMORY_PERSONAL_MEMORY_FILTER_AND_SORT_2026_09_02.md
describe("NativeMemoryManager — filter and sort", () => {
    test("filters the grid by name, case-insensitively", async () => {
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Manoz"), agent("a2", "AgentY"), agent("a3", "Nark")]);
        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");

        fireEvent.input(screen.getByTestId("memory-agent-filter-input"), { target: { value: "MAN" } });

        // "Manoz" contains "MAN" case-insensitively; "AgentY" and "Nark" do not.
        expect(await screen.findByText("Manoz")).toBeInTheDocument();
        expect(screen.queryByText("AgentY")).toBeNull();
        expect(screen.queryByText("Nark")).toBeNull();
    });

    test("clearing the filter (button) restores the full grid", async () => {
        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");

        const input = screen.getByTestId("memory-agent-filter-input") as HTMLInputElement;
        fireEvent.input(input, { target: { value: "Manoz" } });
        expect(screen.queryByText("AgentY")).toBeNull();

        fireEvent.click(screen.getByTestId("memory-agent-filter-clear"));
        expect(input.value).toBe("");
        expect(await screen.findByText("AgentY")).toBeInTheDocument();
    });

    test("Escape clears the filter without hiding the bar", async () => {
        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");

        const input = screen.getByTestId("memory-agent-filter-input") as HTMLInputElement;
        fireEvent.input(input, { target: { value: "Manoz" } });
        fireEvent.keyDown(input, { key: "Escape" });

        expect(input.value).toBe("");
        expect(await screen.findByText("AgentY")).toBeInTheDocument();
        expect(screen.getByTestId("memory-agent-filter-bar")).toBeInTheDocument();
    });

    test("filtering to zero matches shows a distinct 'no match' message", async () => {
        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");

        fireEvent.input(screen.getByTestId("memory-agent-filter-input"), {
            target: { value: "nonexistent" },
        });

        expect(await screen.findByText('No agents match "nonexistent"')).toBeInTheDocument();
        // Distinct from the zero-agents-total empty state.
        expect(screen.queryByText("No agents defined yet.")).toBeNull();
    });

    test("name sort orders the grid alphabetically", async () => {
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Zed"), agent("a2", "Alpha")]);
        const { container } = render(() => <NativeMemoryManager />);
        await screen.findByText("Zed");

        expect(cardTitlesInOrder(container)).toEqual(["Alpha", "Zed"]);
    });

    test("provider sort groups by provider, then name within each group", async () => {
        listAgentDefinitionsMock.mockResolvedValue([
            { id: "a1", name: "Zed", slug: "a1", provider: "claude" } as AgentDefinition,
            { id: "a2", name: "Beta", slug: "a2", provider: "claude" } as AgentDefinition,
            { id: "a3", name: "Alpha", slug: "a3", provider: "codex" } as AgentDefinition,
        ]);
        const { container } = render(() => <NativeMemoryManager />);
        await screen.findByText("Zed");

        fireEvent.change(screen.getByTestId("memory-agent-sort-select"), { target: { value: "provider" } });

        expect(cardTitlesInOrder(container)).toEqual(["Beta", "Zed", "Alpha"]);
    });

    test("count sort ranks resolved counts first (descending), then loading, then error — never mixed", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) => {
            if (req.agent_id === "a1") return Promise.resolve({ files: [{ filename: "x" }] }); // 1 file
            if (req.agent_id === "a2") return Promise.resolve({ files: [{ filename: "x" }, { filename: "y" }] }); // 2 files
            if (req.agent_id === "a3") return Promise.reject(new Error("boom")); // error
            return new Promise(() => {}); // a4: never resolves — stays "loading"
        });
        listAgentDefinitionsMock.mockResolvedValue([
            agent("a1", "OneFile"),
            agent("a2", "TwoFiles"),
            agent("a3", "Errored"),
            agent("a4", "Stuck"),
        ]);
        const { container } = render(() => <NativeMemoryManager />);
        await screen.findByText(/· 2 files$/);
        await screen.findByText("Couldn't read memories");

        fireEvent.change(screen.getByTestId("memory-agent-sort-select"), { target: { value: "count" } });

        expect(cardTitlesInOrder(container)).toEqual(["TwoFiles", "OneFile", "Stuck", "Errored"]);
    });

    test("cards sum their files' tokens and, by default, sort by them, largest first", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) => {
            // Many small files against one large one: tokens, not files, decide.
            if (req.agent_id === "a1") {
                return Promise.resolve({ files: ["a", "b", "c"].map((f) => ({ filename: f, tokens_est: 100 })) });
            }
            return Promise.resolve({ files: [{ filename: "big", tokens_est: 12_400 }] });
        });
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "ManySmall"), agent("a2", "OneLarge")]);
        const { container } = render(() => <NativeMemoryManager />);

        expect(await screen.findByText("~12k tok · 1 file")).toBeInTheDocument();
        expect(await screen.findByText("~300 tok · 3 files")).toBeInTheDocument();
        expect((screen.getByTestId("memory-agent-sort-select") as HTMLSelectElement).value).toBe("tokens");
        expect(cardTitlesInOrder(container)).toEqual(["OneLarge", "ManySmall"]);
        expect(screen.getByText("~12k tok · 1 file").getAttribute("data-hover-tip")).toMatch(/^~12,400 tokens \(est\.\)/);
    });

    test("the fleet line sums every counted agent, takes the median per agent and names those over twice it", async () => {
        const tokens: Record<string, number> = { a1: 100, a3: 120, a4: 900 };
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            Promise.resolve({ files: tokens[req.agent_id] ? [{ filename: "m.md", tokens_est: tokens[req.agent_id] }] : [] })
        );
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "One"), agent("a2", "Empty"), agent("a3", "Three"), agent("a4", "Big")]);
        render(() => <NativeMemoryManager />);
        await waitFor(() =>
            expect(screen.getByTestId("memory-fleet-summary")).toHaveTextContent(
                "Personal Memory: ~1.1k tok across 3 of 4 agents · median ~120 tok per agent · over twice the median: Big ~900 tok"
            )
        );
    });

    test("no fleet line before any agent has memory", async () => {
        render(() => <NativeMemoryManager />);
        expect(await screen.findAllByText("No memories yet")).toHaveLength(2);
        expect(screen.queryByTestId("memory-fleet-summary")).toBeNull();
    });

    test("the launch-cost view names its largest parts' share", async () => {
        const part = (name: string, tokens: number) => ({
            kind: "bundle", name, tokens_est: tokens, size_bytes: tokens * 4, lines: 1, via: "startup_file",
        });
        launchCostMock.mockResolvedValue({
            agent_id: "a1", provider: "claude", startup_file: "CLAUDE.md", delivered_by_file: true,
            parts: [part("A", 600), part("B", 200), part("C", 100), part("D", 60), part("E", 40)], total_tokens_est: 1000,
        });
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Manoz")]);
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        expect(await screen.findByTestId("agent-launch-cost")).toHaveTextContent("The 3 largest parts are 90% of the launch.");
    });

    test("a card says what the agent starts with, and its detail breaks it down", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md", is_index: true, tokens_est: 40 }] });
        const part = (kind: string, name: string, tokens: number, via = "startup_file") => ({
            kind, name, tokens_est: tokens, size_bytes: tokens * 4, lines: 1, via,
        });
        launchCostMock.mockResolvedValue({
            agent_id: "a1",
            provider: "claude",
            startup_file: "CLAUDE.md",
            delivered_by_file: true,
            parts: [part("operator_config", "Operator Config", 4500), part("soul", "Soul", 300), part("personal", "MEMORY.md", 40, "cli")],
            total_tokens_est: 4840,
        });
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Manoz")]);
        render(() => <NativeMemoryManager />);

        // No open pane, so no window: tokens alone, never a guessed share.
        expect(await screen.findByText("Starts with ~4.8k tok")).toBeInTheDocument();
        // Announced too: the card's label replaces its content for a screen reader.
        expect(screen.getByText("Manoz").closest(".memory-agent-card")?.getAttribute("aria-label")).toBe(
            "Manoz — ~40 tok · 1 file — Starts with ~4.8k tok"
        );
        fireEvent.click(screen.getByText("Manoz"));
        const cost = await screen.findByTestId("agent-launch-cost");
        expect(cost).toHaveTextContent("Starts with ~4.8k tok");
        const rows = [...cost.querySelectorAll("tbody tr")].map((r) => r.textContent);
        expect(rows).toEqual([
            "Operator ConfigStartup file~4.5k tok93%",
            "SoulStartup file~300 tok6%",
            "MEMORY.mdLoaded by Claude Code~40 tok1%",
        ]);
        expect(cost.querySelector(".agent-launch-cost-band")).toBeNull();
        // Three parts: "the 3 largest" would be all of them.
        expect(cost).not.toHaveTextContent("largest");
    });

    test("a user-owned startup file isn't counted, and a Global Memory edit refreshes the launch line", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [] });
        const part = (kind: string, tokens: number, via = "startup_file") => ({
            kind, name: kind, tokens_est: tokens, size_bytes: tokens * 4, lines: 1, via,
        });
        const owned = (operator: number) => ({
            agent_id: "a1", provider: "codex", startup_file: "AGENTS.md", delivered_by_file: true,
            parts: [part("operator_config", operator)], total_tokens_est: operator,
        });
        launchCostMock.mockResolvedValue({ ...owned(4500), delivered_by_file: false });
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Manoz")]);
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText("Starts with ~0 tok")).toBeInTheDocument();

        launchCostMock.mockResolvedValue(owned(5200));
        mpsHub.handlers.get("memories:changed")?.({ event: "memories:changed" });
        expect(await screen.findByText("Starts with ~5.2k tok")).toBeInTheDocument();
    });

    test("an agent whose launch doesn't deliver its Personal Memory says so on its card", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "notes.md", tokens_est: 900 }] });
        launchCostMock.mockResolvedValue({
            agent_id: "a1", provider: "codex", startup_file: "AGENTS.md", delivered_by_file: true,
            parts: [{ kind: "operator_config", name: "Operator Config", tokens_est: 4500, size_bytes: 18000, lines: 1, via: "startup_file" }],
            total_tokens_est: 4500,
        });
        listAgentDefinitionsMock.mockResolvedValue([{ ...agent("a1", "Cody"), provider: "codex" } as AgentDefinition]);
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText("Not delivered to Codex CLI agents")).toBeInTheDocument();
        expect(screen.getByText("Cody").closest(".memory-agent-card")?.getAttribute("aria-label")).toBe(
            "Cody — ~900 tok · 1 file — Not delivered to Codex CLI agents — Starts with ~4.5k tok"
        );
    });

    test("coming back to the window refetches the launch costs (a startup file can change on disk)", async () => {
        const cost = (tokens: number) => ({
            agent_id: "a1", provider: "claude", startup_file: "CLAUDE.md", delivered_by_file: true,
            parts: [{ kind: "operator_config", name: "Operator Config", tokens_est: tokens, size_bytes: tokens * 4, lines: 1, via: "startup_file" }],
            total_tokens_est: tokens,
        });
        launchCostMock.mockResolvedValue(cost(4500));
        listAgentDefinitionsMock.mockResolvedValue([agent("a1", "Manoz")]);
        render(() => <NativeMemoryManager />);
        expect(await screen.findByText("Starts with ~4.5k tok")).toBeInTheDocument();

        launchCostMock.mockResolvedValue({ ...cost(4500), delivered_by_file: false });
        window.dispatchEvent(new Event("focus"));
        expect(await screen.findByText("Starts with ~0 tok")).toBeInTheDocument();
    });

    test("'Has memories' hides zero-count cards but never loading or error ones", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) => {
            if (req.agent_id === "a1") return Promise.resolve({ files: [{ filename: "x" }] }); // has memories
            if (req.agent_id === "a2") return Promise.resolve({ files: [] }); // zero — should hide
            if (req.agent_id === "a3") return Promise.reject(new Error("boom")); // error — must stay visible
            return new Promise(() => {}); // a4 — stuck loading, must stay visible
        });
        listAgentDefinitionsMock.mockResolvedValue([
            agent("a1", "HasFiles"),
            agent("a2", "Empty"),
            agent("a3", "Errored"),
            agent("a4", "Stuck"),
        ]);
        render(() => <NativeMemoryManager />);
        await screen.findByText("HasFiles");
        await screen.findByText("Couldn't read memories");

        fireEvent.click(screen.getByTestId("memory-agent-filter-toggle").querySelector("input")!);

        expect(screen.getByText("HasFiles")).toBeInTheDocument();
        expect(screen.queryByText("Empty")).toBeNull();
        expect(screen.getByText("Errored")).toBeInTheDocument();
        expect(screen.getByText("Stuck")).toBeInTheDocument();
    });

    test("sort choice persists across a remount; filter text and the toggle do not", async () => {
        const first = render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");

        fireEvent.change(screen.getByTestId("memory-agent-sort-select"), { target: { value: "provider" } });
        fireEvent.input(screen.getByTestId("memory-agent-filter-input"), { target: { value: "Manoz" } });
        fireEvent.click(screen.getByTestId("memory-agent-filter-toggle").querySelector("input")!);
        first.unmount();

        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");

        expect((screen.getByTestId("memory-agent-sort-select") as HTMLSelectElement).value).toBe("provider");
        expect((screen.getByTestId("memory-agent-filter-input") as HTMLInputElement).value).toBe("");
        expect(
            (screen.getByTestId("memory-agent-filter-toggle").querySelector("input") as HTMLInputElement).checked
        ).toBe(false);
    });

    test("the filter bar does not render in the per-agent detail view", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));

        expect(await screen.findByText("← All agents")).toBeInTheDocument();
        expect(screen.queryByTestId("memory-agent-filter-bar")).toBeNull();
    });
});

// docs/specs/SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md
describe("NativeMemoryManager — reactive updates", () => {
    test("an agent:memory:changed event refetches only that agent's count", async () => {
        render(() => <NativeMemoryManager />);
        await screen.findAllByText("No memories yet"); // initial fetch settled for both

        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1"
                ? Promise.resolve({ files: [{ filename: "MEMORY.md" }] })
                : Promise.resolve({ files: [] })
        );
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});

        expect(await screen.findByText(/· 1 file$/)).toBeInTheDocument();
        // a2's card never re-fetched (still shows the original empty state).
        expect(screen.getByText("AgentY").closest(".memory-agent-card")).toHaveTextContent("No memories yet");
    });

    // ReAgent (PR #2932, non-blocking follow-up): fetchCountFor previously
    // overwrote to {kind: "loading"} unconditionally, including on a
    // reactive refresh of an ALREADY-resolved card -- a visible
    // "Loading…" flash on every write, inconsistent with the feature's own
    // "quiet in-place update" design intent and with
    // refetchSelectedAgentFiles's own deliberate choice not to touch
    // filesLoading for the identical reason.
    test("a reactive count refresh does not flash 'Loading…' for an already-resolved card", async () => {
        vi.useFakeTimers();
        try {
            nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
            render(() => <NativeMemoryManager />);
            await vi.waitFor(() => expect(screen.getAllByText(/· 1 file$/)).toHaveLength(2));

            // Only `files.length` is ever read by the code under test here
            // (fetchCountFor), so a minimal shape is honest about what this
            // test actually needs — not the full NativeMemoryFileMeta.
            let resolveRefresh: ((v: { files: { filename: string }[] }) => void) | undefined;
            nativeMemoryListMock.mockImplementation(
                () =>
                    new Promise((resolve) => {
                        resolveRefresh = resolve;
                    })
            );
            mpsHub.handlers.get("agent:memory:changed:a1")?.({});
            // Past the 250ms debounce -- fetchCountFor has now actually been
            // called and its RPC is in flight (held pending by resolveRefresh).
            await vi.advanceTimersByTimeAsync(250);

            // While the reactive refetch is still in flight, a1's card must
            // still show its OLD resolved count, never "Loading…".
            expect(screen.getByText("Manoz").closest(".memory-agent-card")).toHaveTextContent("1 file");
            expect(screen.getByText("Manoz").closest(".memory-agent-card")).not.toHaveTextContent("Loading");

            resolveRefresh?.({ files: [{ filename: "MEMORY.md" }, { filename: "NOTES.md" }] });
            await vi.waitFor(() =>
                expect(screen.getByText("Manoz").closest(".memory-agent-card")).toHaveTextContent("2 files")
            );
        } finally {
            vi.useRealTimers();
        }
    });

    test("an event refetches an agent even if its card previously errored", async () => {
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1" ? Promise.reject(new Error("boom")) : Promise.resolve({ files: [] })
        );
        render(() => <NativeMemoryManager />);
        await screen.findByText("Couldn't read memories");

        // Whatever broke is fixed now — the next event must get a fresh try,
        // not stay permanently errored until a full remount.
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1"
                ? Promise.resolve({ files: [{ filename: "MEMORY.md" }] })
                : Promise.resolve({ files: [] })
        );
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});

        expect(await screen.findByText(/· 1 file$/)).toBeInTheDocument();
        expect(screen.queryByText("Couldn't read memories")).toBeNull();
    });

    test("rapid repeated events for the same agent debounce into a single refetch", async () => {
        vi.useFakeTimers();
        try {
            render(() => <NativeMemoryManager />);
            await vi.waitFor(() => expect(nativeMemoryListMock).toHaveBeenCalledTimes(2));
            nativeMemoryListMock.mockClear();

            const handler = mpsHub.handlers.get("agent:memory:changed:a1");
            handler?.({});
            handler?.({});
            handler?.({});
            await vi.advanceTimersByTimeAsync(250);

            expect(nativeMemoryListMock).toHaveBeenCalledTimes(1);
        } finally {
            vi.useRealTimers();
        }
    });

    test("an event for the open detail view's agent refreshes its file list in place", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await openFile("MEMORY.md");
        expect(await screen.findByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");

        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }, { filename: "NOTES.md" }] });
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});

        // Still showing the same file's history — the event refreshed the
        // list in place, it did not kick the user back to the file grid.
        expect(screen.getByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");
        // ...and stepping back one level shows the REFRESHED list, proving the
        // in-place refresh actually landed rather than being merely harmless.
        fireEvent.click(screen.getByText("← All files"));
        await waitFor(() => expect(fileTileNames()).toContain("NOTES.md"));
    });

    test("an event for a DIFFERENT agent than the one open in detail view is ignored there", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz")); // opens agent a1
        await waitFor(() => expect(fileTileNames()).toEqual(["MEMORY.md"]));

        nativeMemoryListMock.mockClear();
        mpsHub.handlers.get("agent:memory:changed:a2")?.({});

        // a2's own grid card legitimately refetches in the background (the
        // grid stays reactive even while the detail view is open) — what
        // must NOT happen is a refetch for a1, the agent the open detail
        // view is actually showing.
        await vi.waitFor(() => expect(nativeMemoryListMock).toHaveBeenCalledWith(undefined, { agent_id: "a2" }));
        expect(nativeMemoryListMock).not.toHaveBeenCalledWith(undefined, { agent_id: "a1" });
    });

    test("clears the selected filename if the event's refresh shows it no longer exists", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await openFile("MEMORY.md");
        expect(await screen.findByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");

        // The file that was selected is gone in the refreshed list.
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "OTHER.md" }] });
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});

        // Falls back to the file grid rather than holding a history panel open
        // on a file that no longer exists.
        await waitFor(() => expect(screen.queryByTestId("history-panel")).toBeNull());
        await waitFor(() => expect(fileTileNames()).toEqual(["OTHER.md"]));
    });

    test("subscriptions are re-registered when the agent set changes", async () => {
        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz");
        expect(mpsHub.handlers.has("agent:memory:changed:a1")).toBe(true);
        expect(mpsHub.handlers.has("agent:memory:changed:a2")).toBe(true);

        listAgentDefinitionsMock.mockResolvedValue([agent("a3", "Nark")]);
        // Simulate the agents:changed-driven refetch useAgentDefinitions does
        // internally by re-invoking its own subscribe path is out of scope
        // here (that's useAgentDefinitions' own test surface) — instead
        // re-render to exercise the same agentIdsKey-change code path this
        // effect depends on.
        cleanup();
        render(() => <NativeMemoryManager />);
        await screen.findByText("Nark");

        expect(mpsHub.handlers.has("agent:memory:changed:a1")).toBe(false);
        expect(mpsHub.handlers.has("agent:memory:changed:a2")).toBe(false);
        expect(mpsHub.handlers.has("agent:memory:changed:a3")).toBe(true);
    });

    // Codex P1, PR #2932: a live write to the file already open in the
    // detail view is the scenario this whole feature exists for — the view
    // must pick it up even though agentId:filename don't change. It used to
    // be forced by a REMOUNT per event; since
    // SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.4 a remount would wipe an
    // open draft, so the view stays mounted and gets a bumped refreshNonce,
    // on which it reloads history + content in place.
    test("an event for the open file refreshes the full view in place, without remounting it", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await openFile("MEMORY.md");
        const panel = await screen.findByTestId("history-panel");
        const mountsBefore = historyPanelMountCount;
        const nonceBefore = Number(panel.getAttribute("data-refresh-nonce"));

        // Same file list, same selected file — nothing about agentId or
        // filename changes, only the file's own content on the backend.
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});

        await waitFor(() =>
            expect(Number(screen.getByTestId("history-panel").getAttribute("data-refresh-nonce"))).toBeGreaterThan(
                nonceBefore
            )
        );
        expect(historyPanelMountCount).toBe(mountsBefore);
        expect(screen.getByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");
    });

    test("a refresh that no longer lists the open file keeps it open while it holds unsaved edits", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await openFile("MEMORY.md");
        await screen.findByTestId("history-panel");
        reportDirty?.(true);

        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "OTHER.md" }] });
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});

        // The refresh lands (the nonce moves) but the draft's view survives —
        // it shows a "deleted" banner instead of vanishing with the edits.
        await waitFor(() =>
            expect(Number(screen.getByTestId("history-panel").getAttribute("data-refresh-nonce"))).toBeGreaterThan(0)
        );
        expect(screen.getByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");
    });

    test("back from a full view with unsaved edits asks first", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await openFile("MEMORY.md");
        await screen.findByTestId("history-panel");
        reportDirty?.(true);

        fireEvent.click(screen.getByText("← All files"));
        fireEvent.click(await screen.findByText("Keep editing"));
        expect(screen.getByTestId("history-panel")).toBeInTheDocument();

        fireEvent.click(screen.getByText("← All files"));
        fireEvent.click(await screen.findByText("Discard"));
        await waitFor(() => expect(screen.queryByTestId("history-panel")).toBeNull());
    });

    // Codex P2, PR #2932: refetchSelectedAgentFiles shares latestRequestId
    // with the selectedAgent()-keyed effect. If a change event's refetch
    // completes and becomes the new latestRequestId before the ORIGINAL
    // agent-switch fetch resolves, that original fetch's own .finally()
    // skips setFilesLoading(false) (guarded by the same requestId check) --
    // and if refetchSelectedAgentFiles itself never touched filesLoading,
    // nothing else would ever clear it, leaving the selector permanently
    // disabled/stuck on "Loading…".
    test("does not get stuck loading when an event's refetch resolves before the initial agent-switch fetch", async () => {
        let resolveInitial: ((v: { files: NativeMemoryFileMeta[] }) => void) | undefined;
        nativeMemoryListMock.mockImplementation(
            () =>
                new Promise((resolve) => {
                    resolveInitial = resolve;
                })
        );
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz")); // fires the initial (slow) fetch

        // Still "Loading files…" — the initial fetch has not resolved yet.
        expect(await screen.findByText("Loading files…")).toBeInTheDocument();

        // A change event's refetch fires and resolves BEFORE the initial
        // fetch does — it becomes the new latestRequestId.
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});
        await waitFor(() => expect(fileTileNames()).toEqual(["MEMORY.md"]));

        // The original (now-superseded) initial fetch finally resolves.
        resolveInitial?.({ files: [] });
        await Promise.resolve();

        // Must still reflect the newer, correct result -- not stuck on
        // "Loading files…", and not clobbered back to the stale initial
        // (empty) result either.
        expect(screen.queryByText("Loading files…")).toBeNull();
        expect(fileTileNames()).toEqual(["MEMORY.md"]);
    });

    // Codex P2, PR #2932: fetchCountFor previously guarded only "is this
    // agent still present", not "is this the newest request for this
    // agent". Two overlapping calls for the same agent (e.g. an unusually
    // slow initial fetch, superseded by a fast event-triggered refetch)
    // could let the OLDER response win if it resolves last.
    test("an older, slower count response cannot overwrite a newer one for the same agent", async () => {
        let resolveSlow: ((v: { files: NativeMemoryFileMeta[] }) => void) | undefined;
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) => {
            if (req.agent_id !== "a1") return Promise.resolve({ files: [] });
            return new Promise((resolve) => {
                resolveSlow = resolve;
            });
        });
        render(() => <NativeMemoryManager />);
        await screen.findByText("Manoz"); // initial fetch for a1 now in flight (slow)

        // A change event fires a second, faster request for the same agent,
        // which resolves first with the "true" current count.
        nativeMemoryListMock.mockImplementation((_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "a1"
                ? Promise.resolve({ files: [{ filename: "MEMORY.md" }, { filename: "NOTES.md" }] })
                : Promise.resolve({ files: [] })
        );
        mpsHub.handlers.get("agent:memory:changed:a1")?.({});
        await screen.findByText(/· 2 files$/);

        // The original slow request finally resolves with stale data.
        resolveSlow?.({ files: [] });
        await Promise.resolve();

        // Must still show the newer, correct count on a1's own card
        // specifically — a2's own (genuinely empty) card still legitimately
        // reads "No memories yet" and is not what this assertion is about.
        expect(screen.getByText(/· 2 files$/)).toBeInTheDocument();
        expect(screen.getByText("Manoz").closest(".memory-agent-card")).toHaveTextContent("2 files");
    });

    // ReAgent P1, PR #2932: an unrelated agent appearing/disappearing
    // ANYWHERE in the app changes agentIdsKey() (it's derived from every
    // agent definition, not just ones with memory) and re-runs this whole
    // subscription effect. A pending debounced refetch for an agent that's
    // still present must survive that re-run, not get silently canceled.
    test("a pending debounced refetch survives an unrelated agent appearing elsewhere within the debounce window", async () => {
        vi.useFakeTimers();
        try {
            render(() => <NativeMemoryManager />);
            await vi.waitFor(() => expect(nativeMemoryListMock).toHaveBeenCalledTimes(2));
            nativeMemoryListMock.mockClear();
            nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });

            // Schedule a1's debounced refetch (250ms), then — BEFORE it
            // fires — an unrelated agent (a3) appears elsewhere in the app.
            // useAgentDefinitions() itself subscribes to "agents:changed"
            // (AgentPicker.tsx) via the same mocked muxEventSubscribe hub,
            // so triggering that here re-fetches the agent list for real,
            // exactly as it would from a genuine unrelated create/edit.
            mpsHub.handlers.get("agent:memory:changed:a1")?.({});
            listAgentDefinitionsMock.mockResolvedValue([
                agent("a1", "Manoz"),
                agent("a2", "AgentY"),
                agent("a3", "Nark"),
            ]);
            mpsHub.handlers.get("agents:changed")?.({});
            await vi.waitFor(() => expect(screen.queryByText("Nark")).not.toBeNull());

            // a1's debounce timer must still fire, not have been silently
            // canceled by the resubscribe the agent-list change triggered.
            await vi.advanceTimersByTimeAsync(250);

            expect(nativeMemoryListMock).toHaveBeenCalledWith(undefined, { agent_id: "a1" });
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("NativeMemoryManager — drill-in", () => {
    test("clicking a card opens that agent's detail view, and back returns to the grid", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);

        fireEvent.click(await screen.findByText("Manoz"));

        // Detail view: agent name in the header, back affordance present,
        // grid gone.
        expect(await screen.findByText("← All agents")).toBeInTheDocument();
        expect(screen.queryByText("AgentY")).toBeNull();

        fireEvent.click(screen.getByText("← All agents"));
        expect(await screen.findByText("AgentY")).toBeInTheDocument();
    });

    test("selecting a file mounts the history panel for that agent+file", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [{ filename: "MEMORY.md" }] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await openFile("MEMORY.md");

        expect(await screen.findByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");
    });

    test("surfaces the real error in the detail view when the file list fails", async () => {
        nativeMemoryListMock.mockRejectedValue(new Error("has no working directory"));
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));

        expect(await screen.findByText(/has no working directory/)).toBeInTheDocument();
    });
});

// The file grid replaced the detail header's file `<select>` on 2026-09-04 —
// second screen of the drill-down (agents → files → version history). The
// dropdown could only ever show a filename; these cover what the tiles add on
// top of that, and the extra navigation level they introduce.
describe("NativeMemoryManager — file grid", () => {
    /** A full NativeMemoryFileMeta. The older suites above pass bare
     *  `{ filename }` on purpose (they only assert on navigation), but the
     *  tiles render every field, so anything asserting on tile CONTENT needs
     *  the real shape. */
    function fileMeta(filename: string, over: Partial<NativeMemoryFileMeta> = {}): NativeMemoryFileMeta {
        return {
            filename,
            is_index: false,
            metadata_type: null,
            size_bytes: 512,
            tokens_est: 128,
            lines: 10,
            modified_at: Date.now() - 2 * 86_400_000,
            ...over,
        };
    }

    async function openAgentWithFiles(files: NativeMemoryFileMeta[]): Promise<void> {
        nativeMemoryListMock.mockResolvedValue({ files });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await waitFor(() => expect(document.querySelectorAll(".memory-file-card").length).toBe(files.length));
    }

    test("a Claude agent's MEMORY.md past 200 lines says what Claude Code doesn't load", async () => {
        await openAgentWithFiles([
            fileMeta("MEMORY.md", { is_index: true, lines: 212 }),
            fileMeta("notes.md", { lines: 900 }),
        ]);
        const badges = () => [...document.querySelectorAll(".memory-file-card-badge--warning")];
        expect(badges().map((b) => b.textContent?.trim())).toEqual(["not all loaded"]);
        expect(badges()[0].getAttribute("data-hover-tip")).toBe(
            "Claude Code loads only the first 200 lines, up to 25 KB: lines 201–212 aren't loaded."
        );
    });

    test("an index within the limit, or another provider's, carries no warning", async () => {
        listAgentDefinitionsMock.mockResolvedValue([{ ...agent("a1", "Manoz"), provider: "codex" }]);
        await openAgentWithFiles([fileMeta("MEMORY.md", { is_index: true, lines: 500, size_bytes: 40_000 })]);
        expect(document.querySelector(".memory-file-card-badge--warning")).toBeNull();
    });

    test("a folder found by a guess is badged unverified; the agent's own is not", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [fileMeta("MEMORY.md")], unverified: true });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        expect(await screen.findByText("Unverified folder")).toBeInTheDocument();
        fireEvent.click(screen.getByText("← All agents"));
        nativeMemoryListMock.mockResolvedValue({ files: [fileMeta("MEMORY.md")], unverified: false });
        fireEvent.click(await screen.findByText("AgentY"));
        await waitFor(() => expect(document.querySelectorAll(".memory-file-card").length).toBe(1));
        expect(screen.queryByText("Unverified folder")).toBeNull();
    });

    test("five files or more get a median, a p90 and the count over it; fewer get none", async () => {
        await openAgentWithFiles([10, 20, 30, 40, 50, 60, 70, 80, 90, 4000].map((t, i) => fileMeta(`f${i}.md`, { tokens_est: t })));
        expect(screen.getByTestId("memory-file-distribution")).toHaveTextContent(
            "Per file: median ~55 tok, p90 ~90 tok · 1 file over p90"
        );
        cleanup();
        await openAgentWithFiles([fileMeta("a.md"), fileMeta("b.md")]);
        expect(screen.queryByTestId("memory-file-distribution")).toBeNull();
    });

    test("renders one tile per memory file instead of a dropdown", async () => {
        await openAgentWithFiles([fileMeta("MEMORY.md"), fileMeta("notes.md")]);

        expect(fileTileNames()).toEqual(["MEMORY.md", "notes.md"]);
        // The <select> is gone, not merely hidden behind the tiles.
        expect(screen.queryByRole("combobox")).toBeNull();
    });

    test("a tile carries the metadata the dropdown could not show", async () => {
        await openAgentWithFiles([fileMeta("feedback_x.md", { metadata_type: "feedback", size_bytes: 2048 })]);

        const tile = document.querySelector<HTMLElement>(".memory-file-card")!;
        expect(tile.querySelector(".memory-file-card-badge")).toHaveTextContent("feedback");
        expect(tile.querySelector(".memory-file-card-meta")).toHaveTextContent("~128 tok · 2d ago");
        // Bytes and lines are in the token chip's tooltip, after the exact estimate.
        expect(tile.querySelector(".memory-file-card-tokens")?.getAttribute("data-hover-tip")).toMatch(/^~128 tokens \(est\.\) · 2\.0 KB · 10 lines\n/);
    });

    test("the index file is marked and sorts first, whatever its name", async () => {
        // Returned LAST and named to sort last alphabetically — so passing
        // this can only be the explicit is_index rule, not incidental order.
        await openAgentWithFiles([fileMeta("aaa.md"), fileMeta("zzz_index.md", { is_index: true })]);

        expect(fileTileNames()).toEqual(["zzz_index.md", "aaa.md"]);
        const first = document.querySelector<HTMLElement>(".memory-file-card")!;
        expect(first).toHaveClass("memory-file-card--index");
        expect(first.querySelector(".memory-file-card-badge--index")).toHaveTextContent("index");
    });

    test("keyboard activation opens a file, same as a click", async () => {
        await openAgentWithFiles([fileMeta("MEMORY.md")]);

        const tile = document.querySelector<HTMLElement>(".memory-file-card")!;
        expect(tile).toHaveAttribute("role", "button");
        fireEvent.keyDown(tile, { key: "Enter" });

        expect(await screen.findByTestId("history-panel")).toHaveTextContent("a1:MEMORY.md");
    });

    test("back steps one level at a time: history → file grid → agent grid", async () => {
        await openAgentWithFiles([fileMeta("MEMORY.md")]);
        await openFile("MEMORY.md");
        await screen.findByTestId("history-panel");

        // First back returns to the file grid, NOT all the way to the agents.
        fireEvent.click(screen.getByText("← All files"));
        await waitFor(() => expect(fileTileNames()).toEqual(["MEMORY.md"]));
        expect(screen.queryByTestId("history-panel")).toBeNull();
        expect(screen.queryByText("AgentY")).toBeNull(); // still inside the agent

        // Second back returns to the agent grid.
        fireEvent.click(screen.getByText("← All agents"));
        expect(await screen.findByText("AgentY")).toBeInTheDocument();
    });

    test("the open filename shows in the header only on the history screen", async () => {
        await openAgentWithFiles([fileMeta("MEMORY.md")]);
        expect(document.querySelector(".native-memory-manager-filename")).toBeNull();

        await openFile("MEMORY.md");
        await screen.findByTestId("history-panel");
        expect(document.querySelector(".native-memory-manager-filename")).toHaveTextContent("MEMORY.md");
    });

    test("an agent with no files reads as empty, distinctly from a failed read", async () => {
        nativeMemoryListMock.mockResolvedValue({ files: [] });
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));

        expect(await screen.findByText("This agent hasn't remembered anything yet.")).toBeInTheDocument();
        expect(document.querySelectorAll(".memory-file-card").length).toBe(0);
    });
});

// Pure helpers behind the tile's meta line. The grid test above covers the
// ordinary case; these are the inputs a real memory dir actually produces
// that have no sensible rendering (a brand-new empty file, a stat that came
// back without a timestamp) and would otherwise surface as "0 B · 20790d ago".
describe("MemoryFileCard — label helpers", () => {
    test("formatFileAge buckets by magnitude and never renders epoch zero", () => {
        expect(formatFileAge(Date.now() - 30_000)).toBe("just now");
        expect(formatFileAge(Date.now() - 5 * 60_000)).toBe("5m ago");
        expect(formatFileAge(Date.now() - 3 * 3_600_000)).toBe("3h ago");
        expect(formatFileAge(Date.now() - 4 * 86_400_000)).toBe("4d ago");
        // A missing timestamp is dropped, not rendered as 1970.
        expect(formatFileAge(0)).toBe("");
    });

    test("fileMetaLabel omits segments it has no value for, rather than leaving a dangling separator", () => {
        const base = { filename: "x.md", is_index: false, metadata_type: null, tokens_est: 0, lines: 0 };
        expect(fileMetaLabel({ ...base, size_bytes: 440, tokens_est: 110, modified_at: 0 })).toBe("~110 tok");
        expect(fileMetaLabel({ ...base, size_bytes: 0, tokens_est: 0, modified_at: 0 })).toBe("~0 tok");
    });
});

// New file and Create MEMORY.md moved here from the agent pane's own memory
// view, before the Stash drawer was removed.
describe("NativeMemoryManager — create actions", () => {
    function meta(filename: string, over: Partial<NativeMemoryFileMeta> = {}): NativeMemoryFileMeta {
        return {
            filename,
            is_index: false,
            metadata_type: null,
            size_bytes: 512,
            tokens_est: 128,
            lines: 10,
            modified_at: Date.now() - 86_400_000,
            ...over,
        };
    }

    /** A folder that gains each file written to it, as srv's would. */
    function folderWith(initial: NativeMemoryFileMeta[], extra: Record<string, unknown> = {}) {
        const files = [...initial];
        nativeMemoryListMock.mockImplementation(() => Promise.resolve({ files: [...files], ...extra }));
        nativeMemoryWriteMock.mockImplementation((_c: unknown, req: { filename: string }) => {
            files.push(meta(req.filename, { is_index: req.filename === "MEMORY.md" }));
            return Promise.resolve({});
        });
    }

    async function openManoz(): Promise<void> {
        render(() => <NativeMemoryManager />);
        fireEvent.click(await screen.findByText("Manoz"));
        await screen.findByText("← All agents");
    }

    test("New file writes the named file, refreshes the list and opens it", async () => {
        folderWith([meta("MEMORY.md", { is_index: true })]);
        await openManoz();
        const listCalls = nativeMemoryListMock.mock.calls.length;

        fireEvent.click(await screen.findByRole("button", { name: "New file" }));
        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "ideas" } });
        fireEvent.click(screen.getByRole("button", { name: "Create" }));

        await waitFor(() =>
            expect(nativeMemoryWriteMock).toHaveBeenCalledWith(
                undefined,
                { agent_id: "a1", filename: "ideas.md", content: "", provenance: { source: "human" }, create_only: true }
            )
        );
        expect((await screen.findByTestId("history-panel")).textContent).toBe("a1:ideas.md");
        expect(nativeMemoryListMock.mock.calls.length).toBeGreaterThan(listCalls);

        // Back on the file grid, the new file is one of the tiles.
        fireEvent.click(screen.getByText("← All files"));
        await waitFor(() => expect(fileTileNames()).toContain("ideas.md"));
    });

    test("Enter in the name box creates it, and Escape cancels", async () => {
        folderWith([meta("MEMORY.md", { is_index: true })]);
        await openManoz();

        fireEvent.click(await screen.findByRole("button", { name: "New file" }));
        fireEvent.keyDown(screen.getByLabelText("File name"), { key: "Escape" });
        expect(screen.queryByLabelText("File name")).toBeNull();
        expect(nativeMemoryWriteMock).not.toHaveBeenCalled();

        fireEvent.click(screen.getByRole("button", { name: "New file" }));
        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "notes.md" } });
        fireEvent.keyDown(screen.getByLabelText("File name"), { key: "Enter" });
        await waitFor(() => expect(nativeMemoryWriteMock).toHaveBeenCalledTimes(1));
    });

    test("a bad or taken name is refused before anything is written", async () => {
        folderWith([meta("MEMORY.md", { is_index: true }), meta("taken.md")]);
        await openManoz();

        fireEvent.click(await screen.findByRole("button", { name: "New file" }));
        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "bad name" } });
        fireEvent.click(screen.getByRole("button", { name: "Create" }));
        expect(await screen.findByText("Filename may only use letters, numbers, '-' and '_'.")).toBeInTheDocument();
        await waitFor(() => expect(document.querySelector("[data-pending]")).toBeNull());

        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "taken" } });
        fireEvent.click(screen.getByRole("button", { name: "Create" }));
        expect(await screen.findByText("taken.md already exists.")).toBeInTheDocument();
        expect(nativeMemoryWriteMock).not.toHaveBeenCalled();
    });

    test("a name that differs only in capitals is taken too, so it can't replace the file", async () => {
        folderWith([meta("MEMORY.md", { is_index: true })]);
        await openManoz();

        fireEvent.click(await screen.findByRole("button", { name: "New file" }));
        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "memory" } });
        fireEvent.click(screen.getByRole("button", { name: "Create" }));

        expect(await screen.findByText("memory.md already exists.")).toBeInTheDocument();
        expect(nativeMemoryWriteMock).not.toHaveBeenCalled();
    });

    test("the files are read again after the websocket reconnects", async () => {
        folderWith([meta("notes.md")]);
        await openManoz();
        await waitFor(() => expect(fileTileNames()).toContain("notes.md"));

        // Written while the socket was down: no change event arrives for it.
        nativeMemoryListMock.mockResolvedValue({ files: [meta("notes.md"), meta("MEMORY.md", { is_index: true })] });
        for (const reconnected of reconnectHandlers) reconnected();

        await waitFor(() => expect(fileTileNames()).toContain("MEMORY.md"));
    });

    test("a failed write says why and keeps the name box open", async () => {
        folderWith([meta("MEMORY.md", { is_index: true })]);
        nativeMemoryWriteMock.mockRejectedValue(new Error("disk full"));
        await openManoz();

        fireEvent.click(await screen.findByRole("button", { name: "New file" }));
        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "ideas" } });
        fireEvent.click(screen.getByRole("button", { name: "Create" }));
        expect(await screen.findByText("Create failed: disk full")).toBeInTheDocument();
        expect(screen.getByLabelText("File name")).toBeInTheDocument();
    });

    test("Create MEMORY.md writes the starter index when the folder has none", async () => {
        folderWith([meta("notes.md")]);
        await openManoz();

        fireEvent.click(await screen.findByRole("button", { name: "Create MEMORY.md" }));

        await waitFor(() => expect(nativeMemoryWriteMock).toHaveBeenCalledTimes(1));
        const [, req] = nativeMemoryWriteMock.mock.calls[0];
        expect(req.agent_id).toBe("a1");
        expect(req.filename).toBe("MEMORY.md");
        expect(req.content).toMatch(/^# Memory Index/);
        expect(req.provenance).toEqual({ source: "human" });
        expect((await screen.findByTestId("history-panel")).textContent).toBe("a1:MEMORY.md");
    });

    test("an empty folder offers both actions; one with an index offers only New file", async () => {
        folderWith([]);
        await openManoz();
        expect(await screen.findByRole("button", { name: "Create MEMORY.md" })).toBeInTheDocument();
        expect(screen.getByRole("button", { name: "New file" })).toBeInTheDocument();

        cleanup();
        folderWith([meta("MEMORY.md", { is_index: true })]);
        await openManoz();
        await screen.findByRole("button", { name: "New file" });
        expect(screen.queryByRole("button", { name: "Create MEMORY.md" })).toBeNull();
    });

    test("a folder found by a guess can't be written to, and says so", async () => {
        folderWith([], { unverified: true });
        await openManoz();
        await screen.findByText("Unverified folder");
        expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();
        expect(screen.getByRole("button", { name: "Create MEMORY.md" })).toBeDisabled();
    });

    test("a write that finishes after another file was opened leaves that file open", async () => {
        folderWith([meta("MEMORY.md", { is_index: true }), meta("notes.md")]);
        let finish: (v: unknown) => void = () => {};
        nativeMemoryWriteMock.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
        await openManoz();
        fireEvent.click(await screen.findByRole("button", { name: "New file" }));
        fireEvent.input(screen.getByLabelText("File name"), { target: { value: "late" } });
        fireEvent.click(screen.getByRole("button", { name: "Create" }));
        await waitFor(() => expect(nativeMemoryWriteMock).toHaveBeenCalledTimes(1));

        fireEvent.click(screen.getByText("notes.md"));
        expect((await screen.findByTestId("history-panel")).textContent).toBe("a1:notes.md");
        finish({});
        await new Promise((r) => setTimeout(r, 30));
        expect(screen.getByTestId("history-panel").textContent).toBe("a1:notes.md");
    });

    test("New file waits while the folder's list is loading or failed, so a name can't replace a file it hasn't seen", async () => {
        nativeMemoryListMock.mockImplementation(() => new Promise(() => {}));
        await openManoz();
        expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();
        cleanup();

        nativeMemoryListMock.mockRejectedValue(new Error("list failed"));
        await openManoz();
        await screen.findByText(/list failed/);
        expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();
        expect(nativeMemoryWriteMock).not.toHaveBeenCalled();
    });
});

// `openMemory("personal", { agentId })` writes `memory:agent` into the pane's
// meta; the section follows it and writes it back as the user moves.
describe("NativeMemoryManager — the agent named by the pane", () => {
    function paneWith(initial: string | null) {
        const [value, setValue] = createSignal<string | null>(initial);
        const setMeta = vi.fn();
        return {
            setValue,
            setMeta,
            pane: {
                meta: () => (value() === null ? {} : { "memory:agent": value() }) as MetaType,
                setMeta,
            },
        };
    }

    const openAgentName = () => document.querySelector(".native-memory-manager-agent-name")?.textContent;

    test("opens on the agent the pane names, not the grid", async () => {
        const { pane } = paneWith("a2");
        render(() => <NativeMemoryManager pane={pane} />);
        await waitFor(() => expect(openAgentName()).toBe("AgentY"));
        expect(nativeMemoryListMock).toHaveBeenCalledWith(undefined, { agent_id: "a2" });
    });

    test("moves to another agent when the pane is asked for one, even with an agent already open", async () => {
        const { pane, setValue } = paneWith("a2");
        render(() => <NativeMemoryManager pane={pane} />);
        await waitFor(() => expect(openAgentName()).toBe("AgentY"));

        setValue("a1");
        await waitFor(() => expect(openAgentName()).toBe("Manoz"));
    });

    test("stays on the grid when the pane names no agent, or one that doesn't exist", async () => {
        const none = paneWith(null);
        render(() => <NativeMemoryManager pane={none.pane} />);
        expect(await screen.findByText("Manoz")).toBeInTheDocument();
        expect(openAgentName()).toBeUndefined();
        cleanup();

        const gone = paneWith("deleted-agent");
        render(() => <NativeMemoryManager pane={gone.pane} />);
        expect(await screen.findByText("Manoz")).toBeInTheDocument();
        expect(openAgentName()).toBeUndefined();
    });

    test("marks the agent's header as a link's place only while a link's claim is live (SPEC_DEEP_LINK_FOCUS step 7)", async () => {
        // A link: the resolver claims the pane before the view picks the agent.
        claimPaneFocus("mem");
        const [linkedMeta, setLinkedMeta] = createSignal<Record<string, unknown>>({ "memory:agent": "a2", "deeplink:focus": true });
        const linked = { blockId: "mem", meta: () => linkedMeta() as MetaType, setMeta: vi.fn() };
        render(() => (
            <div data-blockid="mem">
                <NativeMemoryManager pane={linked} />
            </div>
        ));
        const header = await waitFor(() => {
            const el = document.querySelector<HTMLElement>(".native-memory-manager-header");
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
            return el!;
        });
        expect(document.activeElement).toBe(header);
        // The request running again while the mark is on (the agents' list refreshing) does not mark it again: the
        // outline keeps its 3 s.
        const scrolled = vi.fn();
        header.scrollIntoView = scrolled;
        setLinkedMeta({ ...linkedMeta(), "memory:other": 1 });
        await new Promise((r) => setTimeout(r, 50));
        expect(scrolled).not.toHaveBeenCalled();
        document.dispatchEvent(new KeyboardEvent("keydown"));
        cleanup();

        // A pane restored on an agent, no link: nothing is marked.
        const restored = { blockId: "mem2", meta: () => ({ "memory:agent": "a2" }) as MetaType, setMeta: vi.fn() };
        render(() => (
            <div data-blockid="mem2">
                <NativeMemoryManager pane={restored} />
            </div>
        ));
        await waitFor(() => expect(openAgentName()).toBe("AgentY"));
        await new Promise((r) => setTimeout(r, 50));
        expect(document.querySelector(".deeplink-place-mark")).toBeNull();
    });

    test("writes the agent it opens, and clears it on Back, into the pane's meta", async () => {
        const { pane, setMeta } = paneWith(null);
        render(() => <NativeMemoryManager pane={pane} />);
        fireEvent.click(await screen.findByText("Manoz"));
        expect(setMeta).toHaveBeenLastCalledWith({ "memory:agent": "a1" });

        fireEvent.click(await screen.findByText("← All agents"));
        expect(setMeta).toHaveBeenLastCalledWith({ "memory:agent": null });
    });

    test("goes back to the agents when a link from another program opens it (deep links G4e)", async () => {
        const [meta, setPaneMeta] = createSignal<MetaType>({ "memory:agent": "a2" } as MetaType);
        const setMeta = vi.fn();
        render(() => <NativeMemoryManager pane={{ meta, setMeta }} />);
        await waitFor(() => expect(openAgentName()).toBe("AgentY"));

        setPaneMeta({ "deeplink:reset": 1_000 } as MetaType);
        await waitFor(() => expect(openAgentName()).toBeUndefined());
        expect(setMeta).toHaveBeenCalledWith({ "deeplink:reset": null });
        expect(setMeta).toHaveBeenLastCalledWith({ "memory:agent": null });
        expect(await screen.findByText("Manoz")).toBeInTheDocument();
    });
});
