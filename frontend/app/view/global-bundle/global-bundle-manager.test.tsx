// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// GlobalBundleManager — Memory → Global as TILES FIRST, expanding to
// a full view (docs/specs/SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.3),
// with the editor pinned to the bottom, a base-carrying save and dirty-draft
// protection (§2.4).
//
// The read-only "Claude Code provider config" CLAUDE.md (the file in the
// isolated config dir a spawned agent actually launches with — NOT part of
// AgentMux's own Global Memory composition, codex P1 PR #2794;
// SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §4, §7) is a lock-badged
// tile now; its path and content show in its full view. The sibling
// ~/.claude host-CLI-config display stays gone
// (SPEC_ARMORY_DROP_HOST_CLI_CONFIG_BLOCK_2026_09_01.md).

import { createHash } from "node:crypto";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { Bundle } from "@/app/store/rpc-api";
import { applyFullConfig } from "@/app/store/config-signals";

const CLAUDE_CONFIG_PATH = "/home/user/.agentmux/shared/providers/claude/CLAUDE.md";

const listMemoriesMock = vi.fn();
/** `globalmemory:sections`; rejects unless a test says what's delivered. */
const sectionsMock = vi.fn();
const getClaudeGlobalConfigMock = vi.fn();
const upsertMock = vi.fn();
const upsertSystemMock = vi.fn();
const reorderMock = vi.fn();
const historyMock = vi.fn();
const diffMock = vi.fn();
const revertMock = vi.fn();
/** `globalmemory:removed`: nothing removed unless a test says so. */
const removedMock = vi.fn();
/** `globalmemory:reach_list` and `globalmemory:set_reach`: where each entry goes. */
const reachListMock = vi.fn();
const setReachMock = vi.fn();
/** `setconfig`: the app setting that holds the entries shared with limited providers. */
const setConfigMock = vi.fn();
// "Bring Global Memory from…": nothing to offer unless a test says so.
const importSourcesMock = vi.fn((..._args: unknown[]) => Promise.resolve({ list_id: "l", scope: "shared", sources: [] }));
const importMock = vi.fn((..._args: unknown[]) => Promise.resolve({ added: 0, renamed: 0 }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListBundlesCommand: (...args: unknown[]) => listMemoriesMock(...args),
        GetClaudeGlobalConfigCommand: (...args: unknown[]) => getClaudeGlobalConfigMock(...args),
        UpsertBundleCommand: (...args: unknown[]) => upsertMock(...args),
        UpsertSystemBundleCommand: (...args: unknown[]) => upsertSystemMock(...args),
        ReorderGlobalBundlesCommand: (...args: unknown[]) => reorderMock(...args),
        GlobalMemoryHistoryCommand: (...args: unknown[]) => historyMock(...args),
        GlobalMemoryDiffCommand: (...args: unknown[]) => diffMock(...args),
        GlobalMemoryRevertCommand: (...args: unknown[]) => revertMock(...args),
        GlobalMemoryRemovedCommand: (...args: unknown[]) => removedMock(...args),
        GlobalMemoryReachListCommand: (...args: unknown[]) => reachListMock(...args),
        GlobalMemorySetReachCommand: (...args: unknown[]) => setReachMock(...args),
        SetConfigCommand: (...args: unknown[]) => setConfigMock(...args),
        GlobalMemoryImportSourcesCommand: (...args: unknown[]) => importSourcesMock(...args),
        GlobalMemoryImportCommand: (...args: unknown[]) => importMock(...args),
        GlobalMemorySectionsCommand: (...args: unknown[]) => sectionsMock(...args),
    },
}));

const mpsHub = vi.hoisted(() => ({ handlers: new Map<string, () => void>() }));
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = {
        muxEventSubscribe: vi.fn((sub: { eventType: string; handler: () => void }) => {
            mpsHub.handlers.set(sub.eventType, sub.handler);
            return () => mpsHub.handlers.delete(sub.eventType);
        }),
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});

import { GlobalBundleManager } from "./global-bundle-manager";

/** A delivered Global Memory section with `tokens` estimated tokens. */
function section(id: string, tokens: number, isSystem = false) {
    return { id, name: id, is_system: isSystem, text: "x".repeat(tokens * 4), size_bytes: tokens * 4, tokens_est: tokens };
}

function bundle(id: string, name: string, instructions: string, over: Partial<Bundle> = {}): Bundle {
    return {
        id,
        name,
        description: "",
        is_blank: false,
        is_global: true,
        provider: "",
        model: "",
        instructions,
        instructions_by_provider: "{}",
        context_files: "[]",
        mcp_servers: "[]",
        skills: "[]",
        sort_order: 0,
        is_system: false,
        created_at: 1,
        updated_at: Date.now() - 2 * 3_600_000,
        ...over,
    };
}

/** The server's content_hash for a Global Memory entry. */
const serverHash = (name: string, instructions: string) =>
    createHash("sha256").update(`${name}\0${instructions}`).digest("hex");

const tileTitles = () =>
    Array.from(document.querySelectorAll('[data-testid="global-memory-tile"] .memory-file-card-title')).map(
        (el) => el.textContent
    );

async function openTile(title: string): Promise<void> {
    const tile = await waitFor(() => {
        const el = Array.from(document.querySelectorAll<HTMLElement>('[data-testid="global-memory-tile"]')).find(
            (t) => t.querySelector(".memory-file-card-title")?.textContent === title
        );
        if (!el) throw new Error(`no tile ${title}`);
        return el;
    });
    fireEvent.click(tile);
}

const textarea = () => document.querySelector<HTMLTextAreaElement>(".memory-content-textarea");

afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
});

beforeEach(() => {
    for (const m of [listMemoriesMock, sectionsMock, getClaudeGlobalConfigMock, upsertMock, upsertSystemMock, reorderMock, historyMock, diffMock, revertMock, removedMock, reachListMock, setReachMock, setConfigMock]) {
        m.mockReset();
    }
    removedMock.mockResolvedValue({ entries: [] });
    reachListMock.mockRejectedValue(new Error("no srv"));
    mpsHub.handlers.clear();
    localStorage.clear();
    listMemoriesMock.mockResolvedValue([]);
    sectionsMock.mockRejectedValue(new Error("no srv"));
    getClaudeGlobalConfigMock.mockResolvedValue({ path: CLAUDE_CONFIG_PATH, content: null, exists: false });
    historyMock.mockResolvedValue({ versions: [] });
    upsertMock.mockImplementation((_c: unknown, b: Bundle) => Promise.resolve({ ...b, id: b.id || "new-id" }));
    reorderMock.mockResolvedValue({ updated: 1 });
});

// What was taken out of Global Memory is listed with who removed it and when,
// and Restore reverts the entry to the version that recorded the removal.
describe("GlobalBundleManager — removed entries", () => {
    const removedEntry = (over: Record<string, unknown> = {}) => ({
        id: "gone-1",
        name: "Old rules",
        version_id: "v-remove",
        removed_at: Date.now() - 3 * 3_600_000,
        removed_by: "agent2",
        ...over,
    });

    test("lists each removed entry with who removed it and when; shows nothing when none are", async () => {
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x")]);
        removedMock.mockResolvedValue({ entries: [removedEntry(), removedEntry({ id: "gone-2", name: "Older", removed_by: "armory-ui" })] });
        render(() => <GlobalBundleManager />);

        const rows = await waitFor(() => {
            const r = Array.from(document.querySelectorAll('[data-testid="global-memory-removed"] .global-bundle-removed-row'));
            if (r.length !== 2) throw new Error("not listed yet");
            return r;
        });
        expect(rows[0].textContent).toContain("Old rules");
        expect(rows[0].textContent).toContain("Removed by agent2 · 3h ago");
        expect(rows[1].textContent).toContain("Removed by you");
    });

    test("no Removed section when nothing was removed", async () => {
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
        expect(document.querySelector('[data-testid="global-memory-removed"]')).toBeNull();
    });

    test("Restore reverts to the removal's version, then reloads", async () => {
        listMemoriesMock.mockResolvedValue([]);
        removedMock.mockResolvedValue({ entries: [removedEntry()] });
        revertMock.mockResolvedValue({ version: null });
        render(() => <GlobalBundleManager />);
        const restore = await screen.findByText("Restore");

        removedMock.mockResolvedValue({ entries: [] });
        fireEvent.click(restore);

        await waitFor(() => expect(revertMock).toHaveBeenCalledTimes(1));
        expect(revertMock.mock.calls[0][1]).toEqual({ id: "gone-1", target_version_id: "v-remove" });
        await waitFor(() => expect(document.querySelector('[data-testid="global-memory-removed"]')).toBeNull());
    });

    test("a failed restore says so and leaves the entry listed", async () => {
        removedMock.mockResolvedValue({ entries: [removedEntry()] });
        revertMock.mockRejectedValue(new Error("no such version"));
        render(() => <GlobalBundleManager />);
        fireEvent.click(await screen.findByText("Restore"));

        expect(await screen.findByText(/Restore failed: no such version/)).toBeInTheDocument();
        expect(document.querySelectorAll(".global-bundle-removed-row")).toHaveLength(1);
    });
});

// Where an entry goes: the switch in its full view sends it to every proven machine or keeps it
// here, and srv's answer, not a guess, is what it shows.
describe("GlobalBundleManager — where an entry goes", () => {
    const reachRadios = () => Array.from(document.querySelectorAll<HTMLElement>('[aria-label="Where this memory goes"] [role="radio"]'));
    const checked = () => reachRadios().find((r) => r.getAttribute("aria-checked") === "true")?.textContent;

    test("an entry's full view shows where it goes, as srv says", async () => {
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x"), bundle("b", "Beta", "y")]);
        reachListMock.mockResolvedValue({ entries: [{ id: "a", reach: "fleet" }, { id: "b", reach: "machine" }] });
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        await waitFor(() => expect(checked()).toBe("Every host on the network"));
        expect(reachRadios().map((r) => r.textContent)).toEqual(["Every host on the network", "This machine only"]);

        cleanup();
        render(() => <GlobalBundleManager />);
        await openTile("Beta");
        await waitFor(() => expect(checked()).toBe("This machine only"));
    });

    test("choosing the other option asks srv for it and shows srv's answer", async () => {
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x")]);
        reachListMock.mockResolvedValue({ entries: [{ id: "a", reach: "fleet" }] });
        setReachMock.mockResolvedValue({ id: "a", reach: "machine" });
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        await waitFor(() => expect(checked()).toBe("Every host on the network"));

        fireEvent.click(reachRadios()[1]);
        await waitFor(() => expect(setReachMock).toHaveBeenCalledTimes(1));
        expect(setReachMock.mock.calls[0][1]).toEqual({ id: "a", reach: "machine" });
        await waitFor(() => expect(checked()).toBe("This machine only"));
    });

    test("a refused change says so and leaves the switch where it was", async () => {
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x")]);
        reachListMock.mockResolvedValue({ entries: [{ id: "a", reach: "fleet" }] });
        setReachMock.mockRejectedValue(new Error("disk full"));
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        await waitFor(() => expect(checked()).toBe("Every host on the network"));

        fireEvent.click(reachRadios()[1]);
        expect(await screen.findByText(/Could not change where this memory goes: disk full/)).toBeInTheDocument();
        expect(checked()).toBe("Every host on the network");
    });

    test("no switch for an AgentMux entry, and none before srv has said where entries go", async () => {
        listMemoriesMock.mockResolvedValue([bundle("sys-1", "Policy", "p", { is_system: true }), bundle("a", "Alpha", "x")]);
        reachListMock.mockResolvedValue({ entries: [{ id: "sys-1", reach: "machine" }, { id: "a", reach: "fleet" }] });
        render(() => <GlobalBundleManager />);
        await openTile("Policy");
        await screen.findByText("Remove");
        expect(reachRadios()).toHaveLength(0);

        cleanup();
        reachListMock.mockRejectedValue(new Error("no srv"));
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        await screen.findByText("Remove");
        expect(reachRadios()).toHaveLength(0);
    });
});

describe("GlobalBundleManager — a removed memory can come back", () => {
    test("the question says where it can be restored, for an entry of the person's own", async () => {
        listMemoriesMock.mockResolvedValue([bundle("sys-1", "Policy", "p", { is_system: true }), bundle("a", "Alpha", "x")]);
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        fireEvent.click(await screen.findByText("Remove"));
        expect(await screen.findByText(/restore it later under Removed/)).toBeInTheDocument();

        cleanup();
        render(() => <GlobalBundleManager />);
        await openTile("Policy");
        fireEvent.click(await screen.findByText("Remove"));
        expect(await screen.findByText(/Remove "Policy" from Global Memory/)).toBeInTheDocument();
        expect(screen.queryByText(/under Removed/)).toBeNull();
    });
});

// Sharing with limited providers: the switch in an entry's full view writes the app setting, and an entry
// marked there wears a badge on its tile.
describe("GlobalBundleManager — share with limited providers", () => {
    const shareSwitch = () => document.querySelector<HTMLElement>('[aria-label="Share this memory with limited providers"]');
    const withShared = (ids: unknown) => applyFullConfig({ settings: { "memory:share_with_limited": ids } } as any);

    test("an entry's switch shows whether it is marked, with how many are", async () => {
        withShared(["a"]);
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x"), bundle("b", "Beta", "y")]);
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        await waitFor(() => expect(shareSwitch()?.getAttribute("aria-checked")).toBe("true"));
        expect(screen.getByText("Share with limited providers (1 of 2 shared)")).toBeInTheDocument();
        cleanup();
        render(() => <GlobalBundleManager />);
        await openTile("Beta");
        await waitFor(() => expect(shareSwitch()?.getAttribute("aria-checked")).toBe("false"));
    });

    test("turning it on writes the list with this entry added, dropping ids that no longer exist", async () => {
        withShared(["a", "gone"]);
        setConfigMock.mockResolvedValue(undefined);
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x"), bundle("b", "Beta", "y")]);
        render(() => <GlobalBundleManager />);
        await openTile("Beta");
        await waitFor(() => expect(shareSwitch()).not.toBeNull());
        fireEvent.click(shareSwitch()!);
        await waitFor(() => expect(setConfigMock).toHaveBeenCalledTimes(1));
        expect(setConfigMock.mock.calls[0][1]).toEqual({ "memory:share_with_limited": ["a", "b"] });
    });

    test("a refused write says so", async () => {
        withShared([]);
        setConfigMock.mockRejectedValue(new Error("disk full"));
        listMemoriesMock.mockResolvedValue([bundle("a", "Alpha", "x")]);
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        await waitFor(() => expect(shareSwitch()).not.toBeNull());
        fireEvent.click(shareSwitch()!);
        expect(await screen.findByText(/Could not change whether this memory is shared with limited providers: disk full/)).toBeInTheDocument();
    });

    test("a marked entry's tile says so; an AgentMux entry has no switch", async () => {
        withShared(["a"]);
        listMemoriesMock.mockResolvedValue([bundle("sys-1", "Policy", "p", { is_system: true }), bundle("a", "Alpha", "x"), bundle("b", "Beta", "y")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
        const badge = (kind: string, title: string) =>
            Array.from(document.querySelectorAll(`[data-kind="${kind}"]`)).find((el) => el.textContent?.includes(title))?.querySelector(".memory-file-card-badge")?.textContent;
        expect(badge("entry", "Alpha")).toContain("Shared with limited");
        expect(badge("entry", "Beta") ?? "").not.toContain("Shared with limited");
        await openTile("Policy");
        await screen.findByText("Remove");
        expect(shareSwitch()).toBeNull();
    });
});

describe("GlobalBundleManager — tiles first", () => {
    // Cut at one line, a tile wide enough for only the shared words reads like every other built-in one.
    test("a built-in entry's tile is named by what differs, with the full name in its hover and for screen readers", async () => {
        const full = "AgentMux Operator Config: Building widgets";
        listMemoriesMock.mockResolvedValue([
            bundle("sys-1", full, "w", { is_system: true }),
            bundle("sys-2", "AgentMux Operator Config: MuxAPI", "m", { is_system: true }),
            bundle("mine", "AgentMux Operator Config: my notes", "n"),
        ]);
        render(() => <GlobalBundleManager />);

        // A person's own entry keeps its whole name, whatever it starts with.
        await waitFor(() => expect(tileTitles().slice(0, 3)).toEqual(["Building widgets", "MuxAPI", "AgentMux Operator Config: my notes"]));
        const tile = document.querySelector('[data-id="sys-1"]');
        expect(tile?.querySelector(".memory-file-card-title")?.getAttribute("data-hover-tip")).toBe(full);
        expect(tile?.getAttribute("aria-label")?.startsWith(full)).toBe(true);
    });

    test("one tile per entry (system first, badged), then CLAUDE.md, what a host agent is delivered, and + Add memory last", async () => {
        listMemoriesMock.mockResolvedValue([
            bundle("g-b", "Beta", "b", { sort_order: 1 }),
            bundle("g-a", "Alpha", "hello", { sort_order: 0 }),
            bundle("sys-1", "Policy", "p", { is_system: true }),
            bundle("private", "Not global", "x", { is_global: false }),
        ]);
        getClaudeGlobalConfigMock.mockResolvedValue({ path: CLAUDE_CONFIG_PATH, content: "# rules\n", exists: true });
        sectionsMock.mockResolvedValue([section("sys-1", 30, true), section("g-a", 7), section("g-b", 3)]);
        render(() => <GlobalBundleManager />);

        await waitFor(() =>
            expect(tileTitles()).toEqual(["Policy", "Alpha", "Beta", "CLAUDE.md", "Delivered to a Native agent", "+ Add memory"])
        );
        const system = document.querySelector('[data-kind="system"]');
        expect(system?.querySelector(".memory-file-card-badge")?.textContent).toBe("system");
        const claude = document.querySelector('[data-kind="claude-config"]');
        expect(claude?.querySelector(".memory-file-card-badge")?.textContent).toContain("read-only");
        expect(claude?.querySelector(".fa-lock")).not.toBeNull();
        // "tokens · share · updated": what a host agent is delivered.
        await waitFor(() =>
            expect(document.querySelector('[data-id="g-a"] .memory-file-card-meta')?.textContent).toBe("~7 tok · 18% · 2h ago")
        );
        expect(sectionsMock.mock.calls.at(-1)?.[1]).toEqual({ agent_kind: "host" });
        expect(screen.getByTestId("global-memory-token-strip")).toHaveTextContent(
            "Every Native agent starts with ~40 tok of Global Memory"
        );
        expect(document.querySelector('[data-kind="preview"] .memory-file-card-tokens')?.textContent).toBe("~40 tok");
        expect(document.querySelector('[data-kind="claude-config"] .memory-file-card-tokens')?.textContent).toBe("~2 tok");
    });

    test("the Container toggle shows what a container agent is delivered, and names an entry it isn't sent", async () => {
        listMemoriesMock.mockResolvedValue([
            bundle("sys-host", "Widgets", "host only", { is_system: true }),
            bundle("g-a", "Alpha", "hello"),
        ]);
        sectionsMock.mockImplementation((_c: unknown, req: { agent_kind: string }) =>
            Promise.resolve(
                req.agent_kind === "container" ? [section("g-a", 7)] : [section("sys-host", 20, true), section("g-a", 7)]
            )
        );
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(screen.getByTestId("global-memory-token-strip")).toHaveTextContent("~27 tok"));

        fireEvent.click(screen.getByRole("radio", { name: "Container" }));
        await waitFor(() =>
            expect(screen.getByTestId("global-memory-token-strip")).toHaveTextContent(
                "Every Container agent starts with ~7 tok of Global Memory"
            )
        );
        expect(sectionsMock.mock.calls.at(-1)?.[1]).toEqual({ agent_kind: "container" });
        expect(document.querySelector('[data-id="sys-host"] .memory-file-card-meta')?.textContent).toContain(
            "Not sent to Container agents"
        );
        expect(tileTitles()).toContain("Delivered to a Container agent");
    });

    test("Largest first orders the tiles by delivered tokens, and stops dragging", async () => {
        listMemoriesMock.mockResolvedValue([
            bundle("g-a", "Alpha", "a", { sort_order: 0 }),
            bundle("g-b", "Beta", "b", { sort_order: 1 }),
        ]);
        sectionsMock.mockResolvedValue([section("g-a", 5), section("g-b", 50)]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles().slice(0, 2)).toEqual(["Alpha", "Beta"]));
        await waitFor(() => expect(document.querySelector('[data-id="g-b"] .memory-file-card-tokens')).not.toBeNull());

        fireEvent.click(screen.getByRole("radio", { name: "Largest first" }));
        await waitFor(() => expect(tileTitles().slice(0, 2)).toEqual(["Beta", "Alpha"]));
        expect(document.querySelector('[data-id="g-a"]')?.getAttribute("draggable")).toBeNull();
    });

    test("the strip names the 3 largest entries' share, and the startup files that carry Global Memory", async () => {
        listMemoriesMock.mockResolvedValue(["g-a", "g-b", "g-c", "g-d"].map((id) => bundle(id, id, id)));
        sectionsMock.mockResolvedValue([section("g-a", 10), section("g-b", 60), section("g-c", 20), section("g-d", 10)]);
        render(() => <GlobalBundleManager />);
        await waitFor(() =>
            expect(screen.getByTestId("global-memory-token-strip-top")).toHaveTextContent(
                "The 3 largest entries are 90% of Global Memory"
            )
        );
        const files = screen.getByTestId("global-memory-token-strip-files");
        expect(files).toHaveTextContent(/^Sent in .*CLAUDE\.md.*AGENTS\.md.*, except to an agent whose startup file is its user's own/);
        expect(files).not.toHaveTextContent(/no startup file/);
        expect(files.getAttribute("data-hover-tip")).toMatch(/^CLAUDE\.md: .*Claude Code/m);
    });

    test("no startup-file line while nothing is delivered, or srv hasn't said", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "a")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
        expect(screen.queryByTestId("global-memory-token-strip-files")).toBeNull();
        cleanup();

        sectionsMock.mockResolvedValue([]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(screen.getByTestId("global-memory-token-strip")).toHaveTextContent("~0 tok"));
        expect(screen.queryByTestId("global-memory-token-strip-files")).toBeNull();
    });

    test("with no more than 3 entries there is no largest-entries line", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "a")]);
        sectionsMock.mockResolvedValue([section("g-a", 10)]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(screen.getByTestId("global-memory-token-strip")).toHaveTextContent("~10 tok"));
        expect(screen.queryByTestId("global-memory-token-strip-top")).toBeNull();
    });

    test("without srv's figures the tiles still load, with no token chips", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "hello")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
        expect(document.querySelector('[data-id="g-a"] .memory-file-card-tokens')).toBeNull();
        expect(screen.getByTestId("global-memory-token-strip")).toHaveTextContent("Counting tokens…");
    });

    test("uses the Personal Memory tile grid and tile CSS, with no always-visible preview per entry", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "# Big heading\n")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));

        expect(document.querySelector(".native-memory-manager-file-grid .memory-file-card")).not.toBeNull();
        // The 240px markdown preview per card is gone from the grid.
        expect(document.querySelector(".global-bundle-file-content")).toBeNull();
        expect(screen.queryByText("Big heading")).toBeNull();
    });

    test("clicking a tile expands it to the full view, with the Personal Memory back/breadcrumb header", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "# Heading A\n")]);
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");

        expect(await screen.findByText("← All global memory")).toBeInTheDocument();
        expect(document.querySelector(".native-memory-manager-crumbs")?.textContent).toContain("Alpha");
        expect(await screen.findByText("Heading A", { selector: ".heading" })).toBeInTheDocument();
        expect(historyMock).toHaveBeenCalledWith(undefined, { id: "g-a" });

        fireEvent.click(screen.getByText("← All global memory"));
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
    });

    test("keyboard activation opens a tile, same as a click", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "a")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
        fireEvent.keyDown(document.querySelector('[data-id="g-a"]')!, { key: "Enter" });
        expect(await screen.findByText("← All global memory")).toBeInTheDocument();
    });

    test("+ Add memory opens the full view as a new-entry editor, not an inline card", async () => {
        render(() => <GlobalBundleManager />);
        await openTile("+ Add memory");

        expect(await screen.findByText("← All global memory")).toBeInTheDocument();
        expect(screen.getByPlaceholderText("e.g. Coding Standards")).toBeInTheDocument();
        expect(textarea()).not.toBeNull();
        expect(screen.getByText("Add memory")).toBeInTheDocument();
    });

    test("saving a new entry creates it, appends it to the order, and opens it", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "a")]);
        render(() => <GlobalBundleManager />);
        await openTile("+ Add memory");

        fireEvent.input(screen.getByPlaceholderText("e.g. Coding Standards"), { target: { value: "Gamma" } });
        fireEvent.input(textarea()!, { target: { value: "new body" } });
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "a"), bundle("new-id", "Gamma", "new body")]);
        fireEvent.click(screen.getByText("Add memory"));

        await waitFor(() => expect(reorderMock).toHaveBeenCalledWith(undefined, { ids: ["g-a", "new-id"] }));
        const sent = upsertMock.mock.calls[0][1] as Record<string, unknown>;
        expect(sent).toMatchObject({ id: "", name: "Gamma", instructions: "new body", is_global: true });
        expect(sent).not.toHaveProperty("base_sha256"); // nothing to be based on
        await waitFor(() => expect(document.querySelector(".native-memory-manager-crumbs")?.textContent).toContain("Gamma"));
    });

    test("drag-to-reorder moves an entry to the drop target's slot via reorderglobalbrain", async () => {
        listMemoriesMock.mockResolvedValue([
            bundle("g-a", "Alpha", "a", { sort_order: 0 }),
            bundle("g-b", "Beta", "b", { sort_order: 1 }),
            bundle("g-c", "Gamma", "c", { sort_order: 2 }),
        ]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Gamma"));

        const tile = (id: string) => document.querySelector<HTMLElement>(`[data-id="${id}"]`)!;
        expect(tile("g-c").getAttribute("draggable")).toBe("true");
        fireEvent.dragStart(tile("g-c"));
        fireEvent.dragOver(tile("g-a"));
        fireEvent.drop(tile("g-a"));

        await waitFor(() => expect(reorderMock).toHaveBeenCalledWith(undefined, { ids: ["g-c", "g-a", "g-b"] }));
    });

    test("the dragged tile and the tile under it are marked until the drag ends", async () => {
        listMemoriesMock.mockResolvedValue([
            bundle("g-a", "Alpha", "a", { sort_order: 0 }),
            bundle("g-b", "Beta", "b", { sort_order: 1 }),
        ]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Beta"));

        const tile = (id: string) => document.querySelector<HTMLElement>(`[data-id="${id}"]`)!;
        const has = (id: string, cls: string) => tile(id).classList.contains(cls);
        fireEvent.dragStart(tile("g-b"));
        expect(has("g-b", "memory-file-card--dragging")).toBe(true);
        fireEvent.dragOver(tile("g-b")); // over itself: not a target
        expect(has("g-b", "memory-file-card--drop-target")).toBe(false);
        fireEvent.dragOver(tile("g-a"));
        expect(has("g-a", "memory-file-card--drop-target")).toBe(true);
        fireEvent.dragLeave(tile("g-a"));
        expect(has("g-a", "memory-file-card--drop-target")).toBe(false);
        fireEvent.dragEnd(tile("g-b"));
        expect(has("g-b", "memory-file-card--dragging")).toBe(false);
        expect(reorderMock).not.toHaveBeenCalled();
    });

    test("a tile drag over a tile only claims it while a tile is being dragged", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "a", { sort_order: 0 })]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));
        const a = document.querySelector<HTMLElement>('[data-id="g-a"]')!;
        const over = new Event("dragover", { bubbles: true, cancelable: true });
        a.dispatchEvent(over);
        expect(over.defaultPrevented).toBe(false);
        expect(a.classList.contains("memory-file-card--drop-target")).toBe(false);
    });

    test("system entries are not draggable (they never reorder)", async () => {
        listMemoriesMock.mockResolvedValue([bundle("sys-1", "Policy", "p", { is_system: true })]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Policy"));
        expect(document.querySelector('[data-id="sys-1"]')?.getAttribute("draggable")).toBeNull();
    });
});

describe("GlobalBundleManager — full view: pinned editor, base-carrying save, dirty drafts", () => {
    beforeEach(() => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "v1")]);
    });

    async function openAndEdit(): Promise<void> {
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");
        fireEvent.click(await screen.findByText("Edit"));
        await waitFor(() => expect(textarea()).not.toBeNull());
    }

    test("the pinned layout's regions exist: actions + history on top, content at the bottom", async () => {
        render(() => <GlobalBundleManager />);
        await openTile("Alpha");

        const top = await screen.findByTestId("memory-pinned-top");
        const bottom = screen.getByTestId("memory-pinned-bottom");
        expect(top.textContent).toContain("Edit");
        expect(top.querySelector('[data-testid="memory-history"]')).not.toBeNull();
        expect(bottom.querySelector('[data-testid="memory-content"]')).not.toBeNull();
        expect(bottom.textContent).not.toContain("Edit");
        expect(document.querySelector('[role="separator"].memory-pinned-handle')).not.toBeNull();
    });

    test("save sends base_sha256 = the server's content_hash of what the draft started from", async () => {
        await openAndEdit();
        fireEvent.input(textarea()!, { target: { value: "v2" } });
        fireEvent.click(screen.getByText("Save"));

        await waitFor(() => expect(upsertMock).toHaveBeenCalled());
        expect(upsertMock.mock.calls[0][1]).toMatchObject({
            id: "g-a",
            name: "Alpha",
            instructions: "v2",
            is_global: true,
            base_sha256: serverHash("Alpha", "v1"),
        });
    });

    test("a system entry saves through upsertsystemmemory, with its base", async () => {
        listMemoriesMock.mockResolvedValue([bundle("sys-1", "Policy", "p1", { is_system: true })]);
        upsertSystemMock.mockImplementation((_c: unknown, b: Bundle) => Promise.resolve(b));
        render(() => <GlobalBundleManager />);
        await openTile("Policy");
        fireEvent.click(await screen.findByText("Edit"));
        fireEvent.input(textarea()!, { target: { value: "p2" } });
        fireEvent.click(screen.getByText("Save"));

        await waitFor(() => expect(upsertSystemMock).toHaveBeenCalled());
        expect(upsertMock).not.toHaveBeenCalled();
        expect(upsertSystemMock.mock.calls[0][1]).toMatchObject({ base_sha256: serverHash("Policy", "p1") });
    });

    test("Ctrl+S saves and Cmd+S saves", async () => {
        await openAndEdit();
        fireEvent.input(textarea()!, { target: { value: "v2" } });
        fireEvent.keyDown(textarea()!, { key: "s", ctrlKey: true });
        await waitFor(() => expect(upsertMock).toHaveBeenCalledTimes(1));

        fireEvent.click(await screen.findByText("Edit"));
        fireEvent.input(textarea()!, { target: { value: "v3" } });
        fireEvent.keyDown(textarea()!, { key: "s", metaKey: true });
        await waitFor(() => expect(upsertMock).toHaveBeenCalledTimes(2));
    });

    test("Esc cancels a clean draft at once, and asks first when the draft is dirty", async () => {
        await openAndEdit();
        fireEvent.keyDown(textarea()!, { key: "Escape" });
        await waitFor(() => expect(textarea()).toBeNull());
        expect(screen.queryByText("Discard your unsaved changes?")).toBeNull();

        fireEvent.click(await screen.findByText("Edit"));
        fireEvent.input(textarea()!, { target: { value: "dirty" } });
        fireEvent.keyDown(textarea()!, { key: "Escape" });
        expect(await screen.findByText("Discard your unsaved changes?")).toBeTruthy();
        fireEvent.click(screen.getByText("Keep editing"));
        expect(textarea()?.value).toBe("dirty");

        fireEvent.keyDown(textarea()!, { key: "Escape" });
        fireEvent.click(await screen.findByText("Discard"));
        await waitFor(() => expect(textarea()).toBeNull());
    });

    test("a live change to the open entry keeps the dirty draft and shows the banner", async () => {
        await openAndEdit();
        fireEvent.input(textarea()!, { target: { value: "my draft" } });

        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "an agent wrote this")]);
        mpsHub.handlers.get("memories:changed")?.();

        expect(await screen.findByTestId("memory-conflict-banner")).toHaveTextContent(
            "This memory changed since you started editing."
        );
        expect(textarea()?.value).toBe("my draft");

        fireEvent.click(screen.getByText("View change"));
        const diff = screen.getByTestId("memory-conflict-diff").textContent ?? "";
        expect(diff).toContain("- v1");
        expect(diff).toContain("+ an agent wrote this");

        fireEvent.click(screen.getByText("Keep editing"));
        expect(screen.queryByTestId("memory-conflict-banner")).toBeNull();
        expect(textarea()?.value).toBe("my draft");
    });

    test("no banner when a change event leaves the entry's hash equal to the draft's base", async () => {
        await openAndEdit();
        fireEvent.input(textarea()!, { target: { value: "my draft" } });

        // Some OTHER entry changed; this one's name+instructions are identical.
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "v1", { updated_at: 99 }), bundle("g-z", "Zed", "z")]);
        const listCallsBefore = listMemoriesMock.mock.calls.length;
        mpsHub.handlers.get("memories:changed")?.();
        await waitFor(() => expect(listMemoriesMock.mock.calls.length).toBeGreaterThan(listCallsBefore));
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.queryByTestId("memory-conflict-banner")).toBeNull();
        expect(textarea()?.value).toBe("my draft");
    });

    test("a save refused as a conflict keeps the draft and says it wasn't saved", async () => {
        await openAndEdit();
        fireEvent.input(textarea()!, { target: { value: "my draft" } });
        upsertMock.mockRejectedValueOnce(new Error("upsertmemory: conflict: Global Memory entry g-a changed since your edit began"));
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "someone else")]);
        fireEvent.click(screen.getByText("Save"));

        expect(await screen.findByTestId("memory-conflict-banner")).toHaveTextContent("Not saved");
        expect(textarea()?.value).toBe("my draft");

        // "Save anyway" rebases onto what's saved now and overwrites explicitly.
        await waitFor(() => expect(screen.getByText("Save anyway")).not.toBeDisabled());
        fireEvent.click(screen.getByText("Save anyway"));
        await waitFor(() => expect(upsertMock).toHaveBeenCalledTimes(2));
        expect(upsertMock.mock.calls[1][1]).toMatchObject({
            instructions: "my draft",
            base_sha256: serverHash("Alpha", "someone else"),
        });
    });
});

describe("GlobalBundleManager — overlapping refreshes", () => {
    test("a stale list that resolves last never overwrites a fresher one", async () => {
        listMemoriesMock.mockResolvedValueOnce([bundle("g-a", "Alpha", "v0")]);
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("Alpha"));

        let resolveStale: (v: Bundle[]) => void = () => {};
        listMemoriesMock.mockImplementationOnce(() => new Promise<Bundle[]>((r) => (resolveStale = r)));
        listMemoriesMock.mockResolvedValueOnce([bundle("g-a", "Fresh", "v2")]);
        const onChanged = mpsHub.handlers.get("memories:changed");
        expect(onChanged).toBeDefined();
        onChanged!(); // the slow, older refresh
        onChanged!(); // the newer refresh, which answers first
        await waitFor(() => expect(tileTitles()).toContain("Fresh"));

        resolveStale([bundle("g-a", "Stale", "v1")]);
        await new Promise((r) => setTimeout(r, 0));
        expect(tileTitles()).toContain("Fresh");
        expect(tileTitles()).not.toContain("Stale");
    });
});

describe("GlobalBundleManager — read-only CLAUDE.md", () => {
    test("renders nothing for it before the fetch resolves", async () => {
        getClaudeGlobalConfigMock.mockReturnValue(new Promise(() => {}));
        render(() => <GlobalBundleManager />);
        await waitFor(() => expect(tileTitles()).toContain("+ Add memory"));
        expect(tileTitles()).not.toContain("CLAUDE.md");
    });

    test("its full view shows the path and the rendered content, read-only", async () => {
        getClaudeGlobalConfigMock.mockResolvedValue({ path: CLAUDE_CONFIG_PATH, content: "# Global rules\n", exists: true });
        render(() => <GlobalBundleManager />);
        await openTile("CLAUDE.md");

        expect(await screen.findByText(CLAUDE_CONFIG_PATH)).toBeInTheDocument();
        // Rendered as markdown: "# Global rules" becomes a heading.
        expect(screen.getByText("Global rules", { selector: ".heading" })).toBeInTheDocument();
        expect(document.querySelector("textarea")).toBeNull();
        expect(screen.queryByText("Edit")).toBeNull();
        expect(screen.queryByText("Save")).toBeNull();
    });

    test("its full view shows the empty state when no file exists at that path", async () => {
        render(() => <GlobalBundleManager />);
        await openTile("CLAUDE.md");
        expect((await screen.findByText("No file at this path yet.")).classList.contains("global-bundle-file-empty")).toBe(true);
    });

    test("the host CLI config path appears nowhere", async () => {
        getClaudeGlobalConfigMock.mockResolvedValue({ path: CLAUDE_CONFIG_PATH, content: "# Shared rules\n", exists: true });
        render(() => <GlobalBundleManager />);
        await openTile("CLAUDE.md");
        expect(await screen.findByText(CLAUDE_CONFIG_PATH)).toBeInTheDocument();
        expect(document.body.textContent).not.toContain("/home/user/.claude/CLAUDE.md");
    });
});

describe("GlobalBundleManager — combined preview tile", () => {
    test("opens the exact composed block", async () => {
        listMemoriesMock.mockResolvedValue([bundle("g-a", "Alpha", "alpha body")]);
        render(() => <GlobalBundleManager />);
        await openTile("Delivered to a Native agent");
        expect(await screen.findByText("[Workspace] Alpha", { selector: ".heading" })).toBeInTheDocument();
    });
});
