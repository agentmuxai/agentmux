// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `useOffscreenMembers`: which members of a pane count as not on screen — a minimized pane's, and every pane's behind a
 * maximized one (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §5.4).
 */

import { render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { describe, expect, it } from "vitest";

import type { NodeModel } from "@/layout/index";
import { isBlockMagnifyHidden } from "@/app/block/pane-magnify-hidden";
import { isBlockMinimized } from "@/app/block/pane-minimized";
import { useOffscreenMembers } from "./pane-leaf-state";

function setup(initial: { minimized?: boolean; maximized?: string; ids?: string[] }) {
    const ids = initial.ids ?? ["b1", "b2"];
    const [minimized, setMinimized] = createSignal(initial.minimized ?? false);
    const [maximizedId, setMaximizedId] = createSignal<string | undefined>(initial.maximized);
    const nodeModel = {
        nodeId: "n1",
        isMinimized: minimized,
        isMagnified: () => maximizedId() === "n1",
        layoutModel: { localTreeStateAtom: () => ({ magnifiedNodeId: maximizedId() }) },
    } as unknown as NodeModel;
    function Probe() {
        useOffscreenMembers(nodeModel, () => ids);
        return null;
    }
    render(() => <Probe />);
    return { setMinimized, setMaximizedId };
}

const hidden = (id: string) => isBlockMagnifyHidden(id)();
const minimized = (id: string) => isBlockMinimized(id)();

describe("useOffscreenMembers", () => {
    it("marks nothing when no pane is minimized or maximized", () => {
        setup({ ids: ["a1", "a2"] });
        expect(minimized("a1")).toBe(false);
        expect(hidden("a1")).toBe(false);
        expect(hidden("a2")).toBe(false);
    });

    it("marks every member of a minimized pane as minimized", () => {
        const s = setup({ minimized: true, ids: ["b1", "b2"] });
        expect(minimized("b1")).toBe(true);
        expect(minimized("b2")).toBe(true);
        s.setMinimized(false);
        expect(minimized("b1")).toBe(false);
    });

    it("marks every member of another pane as magnify-hidden while a pane is maximized", () => {
        const s = setup({ maximized: "other", ids: ["c1", "c2"] });
        expect(hidden("c1")).toBe(true);
        expect(hidden("c2")).toBe(true);
        // Hidden by the maximize, not minimized: the person did not ask for a chip.
        expect(minimized("c1")).toBe(false);
        s.setMaximizedId(undefined);
        expect(hidden("c1")).toBe(false);
    });

    it("never hides the maximized pane itself, and treats it as on screen even while minimized", () => {
        setup({ minimized: true, maximized: "n1", ids: ["d1", "d2"] });
        expect(hidden("d1")).toBe(false);
        expect(minimized("d1")).toBe(false);
    });
});
