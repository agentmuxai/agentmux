// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The match the search is on is brought in sight: a row that does not show the query opens as the person would open
 * it, folds back when the search moves on, and says so to the bar when it cannot show the match at all.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createCurrentMatchReveal } from "./search-highlights";
import type { SearchPaint } from "./search-paint";

let frames: FrameRequestCallback[] = [];

/** Run the frames the reveal asked for, and those they ask for in turn. */
function flush(): void {
    for (let guard = 0; frames.length > 0 && guard < 20; guard++) {
        const run = frames;
        frames = [];
        for (const cb of run) cb(0);
    }
}

beforeEach(() => {
    frames = [];
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => frames.push(run));
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
});

/** A row whose body is drawn only while it is open; canOpen is whether it has a body to open. */
function mountRow(opts: {
    canOpen: boolean;
    body: string;
    startsOpen?: boolean;
    current?: string;
    offset?: number;
    header?: string;
}) {
    const [searched, setSearched] = createSignal("needle");
    const [currentId, setCurrentId] = createSignal<string | null>(opts.current ?? "row");
    const [currentOffset, setCurrentOffset] = createSignal(opts.offset ?? 0);
    const [open, setOpen] = createSignal(opts.startsOpen ?? false);
    const reports: Array<[string, boolean]> = [];
    const toggle = vi.fn(() => setOpen((o) => !o));
    const paint: SearchPaint = {
        matches: () => new Set(["row"]),
        searched,
        dim: () => false,
        currentId,
        currentOffset,
        reportUnseen: (id, unseen) => reports.push([id, unseen]),
    };
    function Row() {
        let root: HTMLDivElement | undefined;
        createCurrentMatchReveal(() => root, paint, () => "row", { canOpen: () => opts.canOpen, isOpen: open, toggle });
        return (
            <div ref={root}>
                {opts.header ?? "header"} {open() ? opts.body : ""}
            </div>
        );
    }
    render(() => <Row />);
    flush();
    return { reports, toggle, open, setCurrentId, setSearched, setCurrentOffset };
}

describe("the current match", () => {
    it("leaves a row alone that already shows the query", () => {
        const row = mountRow({ canOpen: true, body: "a needle here", startsOpen: true });
        expect(row.toggle).not.toHaveBeenCalled();
        expect(row.reports.at(-1)).toEqual(["row", false]);
    });

    it("opens a row that holds the query where it is shut, and folds it back when the search moves on", () => {
        const row = mountRow({ canOpen: true, body: "a needle here" });
        expect(row.toggle).toHaveBeenCalledTimes(1);
        expect(row.open()).toBe(true);
        expect(row.reports.at(-1)).toEqual(["row", false]);
        row.setCurrentId("other");
        flush();
        expect(row.toggle).toHaveBeenCalledTimes(2);
        expect(row.open()).toBe(false);
    });

    it("says the match is not shown when the row cannot be opened to it", () => {
        const row = mountRow({ canOpen: false, body: "a needle here" });
        expect(row.toggle).not.toHaveBeenCalled();
        expect(row.reports.at(-1)).toEqual(["row", true]);
    });

    it("says so too when the row opens and still does not show it", () => {
        const row = mountRow({ canOpen: true, body: "nothing to see" });
        expect(row.toggle).toHaveBeenCalledTimes(1);
        expect(row.reports.at(-1)).toEqual(["row", true]);
    });

    it("does nothing for a row that is not the current one", () => {
        const row = mountRow({ canOpen: true, body: "a needle here", current: "other" });
        expect(row.toggle).not.toHaveBeenCalled();
        expect(row.reports).toEqual([]);
    });

    it("leaves a row shut when the visible text already shows the current occurrence", () => {
        const row = mountRow({ canOpen: true, header: "a needle header", body: "needle body", offset: 0 });
        expect(row.toggle).not.toHaveBeenCalled();
        expect(row.reports.at(-1)).toEqual(["row", false]);
    });

    it("opens a row for an occurrence past the visible text, and keeps it open for the next one in the same row", () => {
        const row = mountRow({ canOpen: true, header: "a needle header", body: "needle body", offset: 1 });
        expect(row.toggle).toHaveBeenCalledTimes(1);
        expect(row.open()).toBe(true);
        expect(row.reports.at(-1)).toEqual(["row", false]);
        // There are two rendered occurrences and the search is on the third: the open row cannot show it.
        row.setCurrentOffset(2);
        flush();
        expect(row.toggle).toHaveBeenCalledTimes(1);
        expect(row.open()).toBe(true);
        expect(row.reports.at(-1)).toEqual(["row", true]);
        // Moving to another row folds it back.
        row.setCurrentId("other");
        flush();
        expect(row.toggle).toHaveBeenCalledTimes(2);
        expect(row.open()).toBe(false);
    });
});
