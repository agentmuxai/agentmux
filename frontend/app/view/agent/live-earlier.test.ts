// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { LIVE_OLDER_TRIES, liveEarlierMessages } from "./live-earlier";

const { open, archives } = vi.hoisted(() => ({
    open: vi.fn(async (_opts: unknown) => {}),
    archives: vi.fn(async (): Promise<{ archive_zoneid: string; archived_at_ms: number }[]> => []),
}));
vi.mock("./open-history-tab", () => ({ openOrFocusHistoryTab: (o: unknown) => open(o) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentSessionListArchivesCommand: () => archives() } }));

const msg = (line: number) => ({ id: `user_abcd1234_L${line}_0`, type: "user_message", message: "m", timestamp: 1 }) as any;

function source(over: { offset?: number; rolledOff?: boolean; nodes?: any[]; agentId?: string | undefined; loads?: boolean; openFailed?: boolean } = {}) {
    let offset = over.offset ?? 0;
    const loadOlder = vi.fn(async () => {
        if (over.loads !== false) offset = Math.max(0, offset - 200);
    });
    const earlier = liveEarlierMessages({
        blockId: "blk",
        agentId: "agentId" in over ? over.agentId : "def-1",
        history: { historyOffset: () => offset, loadOlder, loadingOlder: () => false, opening: () => false, openFailed: () => over.openFailed ?? false },
        rolledOff: () => over.rolledOff ?? false,
        canPageOlder: () => true,
        nodes: () => over.nodes ?? [msg(500)],
    });
    return { earlier, loadOlder };
}

const waiting = () => false;
const none = () => 0;
const asked = () => (open.mock.calls[0][0] as { at: Record<string, unknown>; agentId: string }).at;

beforeEach(() => {
    open.mockClear();
    archives.mockReset();
    archives.mockResolvedValue([]);
});

describe("before the live pane's loaded messages", () => {
    it("loads an older page while the pane itself pages back", async () => {
        const { earlier, loadOlder } = source({ offset: 500 });
        expect(await earlier.reach(0, waiting, none)).toBe("loaded");
        expect(loadOlder).toHaveBeenCalled();
        expect(open).not.toHaveBeenCalled();
        expect(await source({ offset: 500, loads: false }).earlier.reach(0, waiting, none)).toBe("failed");
    });

    it("hands over to History before the oldest message after several pages found none", async () => {
        const { earlier, loadOlder } = source({ offset: 5_000 });
        expect(await earlier.reach(LIVE_OLDER_TRIES, waiting, none)).toBe("left");
        expect(loadOlder).not.toHaveBeenCalled();
        expect(asked()).toMatchObject({ prompt: "before", at_line: 500 });
    });

    it("opens History where turns have rolled off, without paging past them", async () => {
        const { earlier, loadOlder } = source({ offset: 900, rolledOff: true });
        expect(await earlier.reach(0, waiting, none)).toBe("left");
        expect(loadOlder).not.toHaveBeenCalled();
        expect(asked()).toMatchObject({ prompt: "before", at_line: 500 });
    });

    it("tells History how many presses are still to go", async () => {
        const further = () => 2;
        await source({ rolledOff: true }).earlier.reach(0, waiting, further);
        archives.mockResolvedValue([{ archive_zoneid: "old", archived_at_ms: 1 }]);
        await source().earlier.reach(0, waiting, further);
        expect(open.mock.calls.map((c) => (c[0] as { further?: unknown }).further)).toEqual([further, further]);
    });

    it("asks from after the last gap", async () => {
        const nodes = [msg(10), { id: "history-gap:x", type: "history_link", gap: true }, msg(700)];
        expect(await source({ nodes }).earlier.reach(0, waiting, none)).toBe("left");
        expect(asked()).toMatchObject({ at_line: 700 });
    });

    it("with the whole conversation loaded, opens the newest archived one, and says none when there is none", async () => {
        expect(await source().earlier.reach(0, waiting, none)).toBe("none");
        expect(open).not.toHaveBeenCalled();
        archives.mockResolvedValue([
            { archive_zoneid: "old", archived_at_ms: 1 },
            { archive_zoneid: "new", archived_at_ms: 2 },
        ]);
        expect(await source().earlier.reach(0, waiting, none)).toBe("left");
        expect(asked()).toMatchObject({ prompt: "before", zone: "new" });
        archives.mockRejectedValue(new Error("no"));
        expect(await source().earlier.reach(0, waiting, none)).toBe("failed");
    });

    it("with no History tab to open, only pages the pane", async () => {
        const paged = source({ agentId: undefined, offset: 900, rolledOff: true });
        expect(await paged.earlier.reach(LIVE_OLDER_TRIES + 1, waiting, none)).toBe("loaded");
        const start = source({ agentId: undefined });
        expect(start.earlier.may()).toBe(false);
        expect(await start.earlier.reach(0, waiting, none)).toBe("none");
        expect(open).not.toHaveBeenCalled();
    });
});

describe("whether the pane holds its conversation from the start", () => {
    it("does when nothing is left to load and nothing was dropped", () => {
        const gap = [msg(10), { id: "history-gap:x", type: "history_link", gap: true }, msg(700)];
        expect(source().earlier.whole!()).toBe(true);
        expect([{ offset: 5 }, { rolledOff: true }, { nodes: gap }, { openFailed: true }].map((o) => source(o).earlier.whole!())).toEqual([false, false, false, false]);
    });

    it("tells History whether the person has moved on meanwhile", async () => {
        let moved = false;
        await source({ rolledOff: true }).earlier.reach(0, () => moved, none);
        const { left } = open.mock.calls[0][0] as { left: () => boolean };
        expect(left()).toBe(false);
        moved = true;
        expect(left()).toBe(true);
    });
});
