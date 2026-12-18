// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The palette's history entries (palette-history.ts): the words on the row and bringing the
// agent forward, and the asking itself — debounced, capped, tagged by query so a late answer
// for older words is never shown under newer ones, and silent while nothing is typed or the
// palette is hidden. The RPC is stubbed with answers the test lands by hand.

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HISTORY_DEBOUNCE_MS, HISTORY_LIMIT, historyEntries, usePaletteHistory } from "./palette-history";
import type { InputHistoryItem } from "@/types/rpc/InputHistoryItem";

interface Pending {
    query: string;
    resolve: (res: { entries: InputHistoryItem[] }) => void;
}

const h = vi.hoisted(() => ({
    search: vi.fn(async (..._args: unknown[]): Promise<{ entries: InputHistoryItem[] }> => ({ entries: [] })),
    agents: [] as { agent_id: string; name: string }[],
    pending: [] as Pending[],
}));

vi.mock("./palette-agents", () => ({ goToAgent: vi.fn(async () => {}) }));
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => h.agents }) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentInputHistorySearchCommand: h.search } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

const item = (over: Partial<InputHistoryItem> = {}): InputHistoryItem =>
    Object.assign(
        { id: 1, agent_id: "a1", sent_at_ms: 0, text: "fix the stale site", kind: "message", source: "composer", sends: 1 },
        over,
    );

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const flush = async () => {
    await Promise.resolve();
    await Promise.resolve();
};

let disposeRoot: (() => void) | undefined;
afterEach(() => {
    disposeRoot?.();
    disposeRoot = undefined;
});

function rig() {
    const [query, setQuery] = createSignal("");
    const [live, setLive] = createSignal(true);
    let rows: () => ReturnType<typeof historyEntries> = () => [];
    disposeRoot = createRoot((dispose) => {
        rows = usePaletteHistory(query, live);
        return dispose;
    });
    return { setQuery, setLive, rows: () => rows() };
}

beforeEach(() => {
    h.search.mockClear();
    h.agents = [{ agent_id: "a1", name: "Korp" }];
    h.pending = [];
    h.search.mockImplementation((_client: unknown, req: { query: string }) =>
        new Promise<{ entries: InputHistoryItem[] }>((resolve) => {
            h.pending.push({ query: req.query, resolve });
        }),
    );
});

describe("history entries", () => {
    it("names the row with the words typed (one line) and the agent as its detail, and choosing it brings that agent forward", async () => {
        const openAgent = vi.fn(async (..._args: unknown[]) => {});
        const [row] = historyEntries([item({ text: "fix the\n  stale   site" })], () => "Korp", openAgent);
        expect(row.label).toBe("fix the stale site");
        expect(row.detail).toBe("Korp");
        expect(row.category).toBe("History");
        await row.execute({ forceNew: false });
        expect(openAgent).toHaveBeenCalledWith({ agent_id: "a1", name: "Korp" });
    });

    it("an agent the runtime does not name leaves the detail empty and is opened by its id", async () => {
        const openAgent = vi.fn(async (..._args: unknown[]) => {});
        const [row] = historyEntries([item({ agent_id: "gone" })], () => undefined, openAgent);
        expect(row.detail).toBeUndefined();
        await row.execute({ forceNew: false });
        expect(openAgent).toHaveBeenCalledWith({ agent_id: "gone", name: "gone" });
    });
});

describe("asking for history", () => {
    it("asks nothing while the query is empty or the palette is hidden", async () => {
        const { setLive, rows } = rig();
        await flush();
        await sleep(HISTORY_DEBOUNCE_MS + 50);
        expect(h.search).not.toHaveBeenCalled();
        setLive(false);
        await flush();
        expect(rows()).toEqual([]);
    });

    it("waits for the debounce pause, then asks capped, for every agent", async () => {
        const { setQuery, rows } = rig();
        setQuery("hello");
        await flush();
        expect(h.search).not.toHaveBeenCalled();
        await sleep(HISTORY_DEBOUNCE_MS + 50);
        expect(h.search).toHaveBeenCalledTimes(1);
        expect(h.search.mock.calls[0][1]).toEqual({ query: "hello", limit: HISTORY_LIMIT });
        h.pending[0].resolve({ entries: [item()] });
        await flush();
        expect(rows().map((r) => r.label)).toEqual(["fix the stale site"]);
        expect(rows()[0].detail).toBe("Korp");
    });

    it("discards a late answer for older words: rows answer only the standing query", async () => {
        const { setQuery, rows } = rig();
        setQuery("first");
        await flush();
        await sleep(HISTORY_DEBOUNCE_MS + 50);
        setQuery("second");
        await flush();
        await sleep(HISTORY_DEBOUNCE_MS + 50);
        expect(h.pending.map((p) => p.query)).toEqual(["first", "second"]);
        // The newer answer lands first and shows.
        h.pending[1].resolve({ entries: [item({ text: "second words" })] });
        await flush();
        expect(rows().map((r) => r.label)).toEqual(["second words"]);
        // The older answer lands late and is discarded, not shown under the newer query.
        h.pending[0].resolve({ entries: [item({ text: "first words" })] });
        await flush();
        expect(rows().map((r) => r.label)).toEqual(["second words"]);
        // And while a third query stands unanswered, the second's rows are gone, not mismatched.
        setQuery("third");
        await flush();
        expect(rows()).toEqual([]);
    });
});
