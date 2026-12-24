// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Kanban's place for the window's trail: what it reads, and how a restore puts a card back. */

import { createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mos", () => ({ getObjectValue: () => undefined, makeORef: (t: string, id: string) => `${t}:${id}` }));
const h = vi.hoisted(() => ({ moves: [] as string[] }));
vi.mock("@/app/store/pane-history", async (orig) => ({
    ...(await orig<typeof import("@/app/store/pane-history")>()),
    recordPlaceMove: (blockId: string) => h.moves.push(blockId),
}));

import { placeSourceOf, resetPlaceSourcesForTests } from "@/app/store/place-sources";
import { withKanbanPlace } from "./kanban-place";
import type { KanbanSectionState, SectionProps } from "./kanban-section-state";

const everything = {
    default_board: "main",
    boards: [{ slug: "main" }, { slug: "work" }],
    tasks: [
        { id: "t1", card: { board: "work", num: 1 } },
        { id: "t2", card: { board: "main", num: 2 } },
    ],
};

function mount(loaded: unknown) {
    const calls: string[] = [];
    let selected = "main";
    const base = {
        selectedSlug: () => selected,
        selectBoard: (slug: string) => void ((selected = slug), calls.push(`board:${slug}`)),
        setOpenId: (id: string | null) => void calls.push(`open:${id}`),
        openById: (id: string) => void calls.push(`openById:${id}`),
        openTask: () => null,
        model: { everything: () => loaded },
    } as unknown as KanbanSectionState;
    let state!: KanbanSectionState;
    const dispose = createRoot((d) => {
        state = withKanbanPlace(base, { placeBlockId: "K" } as SectionProps);
        return d;
    });
    return { calls, dispose, state };
}

afterEach(() => resetPlaceSourcesForTests());

describe("the Kanban's place restore", () => {
    it("opens a card on the board it is on now, even when it moved since the place was recorded", () => {
        const { calls, dispose } = mount(everything);
        // The place was recorded on board "main"; the task has since moved to "work".
        expect(placeSourceOf("K")?.restore({ board: "main", task: "t1" })).toBe(true);
        expect(calls).toEqual(["board:work", "open:t1"]);
        dispose();
    });

    it("opens an unlisted task (it may be an older finished one) and shows the plain board when none is named", () => {
        const { calls, dispose } = mount(everything);
        expect(placeSourceOf("K")?.restore({ board: "main", task: "deleted" })).toBe(true);
        expect(calls).toEqual(["open:deleted"]);
        expect(placeSourceOf("K")?.restore({ board: "work" })).toBe(true);
        expect(calls).toEqual(["open:deleted", "board:work", "open:null"]);
        dispose();
    });

    it("shows a card once the board arrives when it is not loaded yet", () => {
        const { calls, dispose } = mount(null);
        expect(placeSourceOf("K")?.restore({ board: "main", task: "t2" })).toBe(true);
        expect(calls).toEqual(["open:t2"]);
        dispose();
    });
});

describe("the Kanban's place clicks", () => {
    it("routes card opens and drawer opens through the error-clearing opener, and still closes", () => {
        const { calls, dispose, state } = mount(everything);
        h.moves.length = 0;
        state.open({ id: "t1" } as never);
        expect(h.moves).toEqual(["K"]);
        state.openById("t2");
        expect(h.moves).toEqual(["K", "K"]);
        state.setOpenId(null);
        expect(h.moves).toEqual(["K", "K", "K"]);
        expect(calls).toEqual(["openById:t1", "openById:t2", "open:null"]);
        dispose();
    });
});
