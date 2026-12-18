// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A match that sits only in a tool's output opens the shut tool row to it (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE
 * §4.3, revised): the result's words are in the index, and a row whose body is not mounted yet opens so the words
 * are in the DOM and the current-match reveal can paint them.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DocumentNode, DocumentState, ToolNode } from "../../../agent-model/types";
import { DocumentRow } from "../virtualization/DocumentRow";
import { SearchPaintContext, type SearchPaint } from "./search-paint";

let frames: FrameRequestCallback[] = [];

/** Run the frames the reveal (and a paint frame) asked for, and those they ask for in turn. */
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
    vi.stubGlobal("cancelAnimationFrame", () => {});
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
});

const tool: ToolNode = {
    type: "tool",
    id: "t1",
    tool: "Bash",
    params: { command: "ls" },
    status: "success",
    collapsed: true,
    summary: "Bash ls",
    result: { stdout: "alpha needle beta", stderr: "", exitCode: 0 },
};

function mount(node: DocumentNode, currentOffset = 0) {
    const state = (): DocumentState =>
        ({
            collapsedNodes: new Set(),
            pinnedNodes: new Set(),
            heldOpenNodes: new Set(),
            scrollPosition: 0,
            selectedNode: null,
        }) as unknown as DocumentState;
    const [docState, setDocState] = createSignal(state());
    const [offset, setOffset] = createSignal(currentOffset);
    const reports: Array<[string, boolean]> = [];
    const paint: SearchPaint = {
        matches: () => new Set(["t1"]),
        searched: () => "needle",
        dim: () => false,
        currentId: () => "t1",
        currentOffset: offset,
        reportUnseen: (id, unseen) => reports.push([id, unseen]),
    };
    const onTogglePin = (id: string) =>
        setDocState((prev) => {
            const pinnedNodes = new Set(prev.pinnedNodes);
            if (pinnedNodes.has(id)) pinnedNodes.delete(id);
            else pinnedNodes.add(id);
            return { ...prev, pinnedNodes };
        });
    const utils = render(() => (
        <SearchPaintContext.Provider value={paint}>
            <DocumentRow
                node={() => node}
                documentState={docState}
                onToggleCollapse={() => {}}
                onTogglePin={onTogglePin}
            />
        </SearchPaintContext.Provider>
    ));
    return { utils, docState, reports, setOffset };
}

describe("a match in a tool's output", () => {
    it("opens a shut tool row, mounts its result text, and says the match is shown", () => {
        const m = mount(tool);
        // Before the reveal runs, the shut row has no result body in the DOM.
        expect(m.utils.container.querySelector(".agent-tool-panel--flow")).toBeNull();
        expect(m.utils.container.textContent).not.toContain("alpha needle beta");
        flush();
        expect(m.docState().pinnedNodes.has("t1")).toBe(true);
        const panel = m.utils.container.querySelector(".agent-tool-panel");
        expect(panel?.classList.contains("agent-tool-panel--flow")).toBe(true);
        expect(m.utils.container.querySelector(".agent-tool-overlay")?.textContent).toContain("alpha needle beta");
        expect(m.reports.at(-1)).toEqual(["t1", false]);
    });

    it("leaves the row shut when the first occurrence is already in its header", () => {
        const inHeader: ToolNode = {
            ...tool,
            params: { command: "echo needle" },
            result: { stdout: "output needle", stderr: "", exitCode: 0 },
        };
        const m = mount(inHeader, 0);
        flush();
        expect(m.docState().pinnedNodes.has("t1")).toBe(false);
        expect(m.reports.at(-1)).toEqual(["t1", false]);
    });

    it("opens the row for the second occurrence, which lives in the shut output", () => {
        const inHeader: ToolNode = {
            ...tool,
            params: { command: "echo needle" },
            result: { stdout: "output needle", stderr: "", exitCode: 0 },
        };
        const m = mount(inHeader, 1);
        flush();
        expect(m.docState().pinnedNodes.has("t1")).toBe(true);
        expect(m.utils.container.querySelector(".agent-tool-overlay")?.textContent).toContain("output needle");
        expect(m.reports.at(-1)).toEqual(["t1", false]);
    });
});
