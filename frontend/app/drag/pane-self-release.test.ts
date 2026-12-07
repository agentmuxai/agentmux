// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A whole-pane drag released over the pane itself tears it off (pane-self-release.ts); any other release is
// decided as before.

import { describe, expect, it } from "vitest";
import { isSelfRelease, offGuidesReleasePayload, pointerOverOwnPane, selfReleasePayload } from "./pane-self-release";

const rect = { top: 100, left: 50, width: 400, height: 300 };
const tile = { kind: "tile", node: { id: "n1" }, sourceTabId: "t1" };
const release = (over: Partial<Parameters<typeof selfReleasePayload>[0]> = {}) =>
    selfReleasePayload({ payload: tile, nodeId: "n1", innermost: true, own: rect, x: 200, y: 200, ...over });

describe("pointerOverOwnPane", () => {
    it("is inside the rect, edges included, and not outside it or without one", () => {
        expect(pointerOverOwnPane(rect, 200, 200)).toBe(true);
        expect(pointerOverOwnPane(rect, 50, 100)).toBe(true);
        expect(pointerOverOwnPane(rect, 450, 400)).toBe(true);
        expect(pointerOverOwnPane(rect, 49, 200)).toBe(false);
        expect(pointerOverOwnPane(rect, 200, 401)).toBe(false);
        expect(pointerOverOwnPane(undefined, 200, 200)).toBe(false);
    });
});

describe("selfReleasePayload", () => {
    it("marks the pane's own drag when the pointer is over the pane, keeping the rest of the payload", () => {
        expect(release()).toEqual({ ...tile, selfRelease: true });
    });

    it("leaves a release over another pane or a gap to the layout's own handling", () => {
        expect(release({ x: 10, y: 10 })).toBeNull();
    });

    it("leaves a release an inner pane's overlay took", () => {
        expect(release({ innermost: false })).toBeNull();
    });

    it("is not another tab's pane (its rect is not in this tree) nor a pane-tab or window-tab drag", () => {
        expect(release({ own: undefined })).toBeNull();
        expect(release({ nodeId: "n2" })).toBeNull();
        expect(release({ payload: { kind: "pane-tab", node: { id: "n1" } } })).toBeNull();
        expect(release({ payload: { kind: "tab" } })).toBeNull();
        expect(release({ payload: null })).toBeNull();
        expect(release({ nodeId: undefined })).toBeNull();
    });
});

describe("isSelfRelease", () => {
    it("is true only for a marked tile payload", () => {
        expect(isSelfRelease({ ...tile, selfRelease: true })).toBe(true);
        expect(isSelfRelease(tile)).toBe(false);
        expect(isSelfRelease({ kind: "pane-tab", selfRelease: true })).toBe(false);
        expect(isSelfRelease(null)).toBe(false);
    });
});

// A release over another pane's page, on none of its guides, while the red place still offers the tear-off: the
// pane tears off instead of going back with nothing dropped (#49479; seen with a browser pane under the pointer).
describe("offGuidesReleasePayload", () => {
    const off = (over: Partial<Parameters<typeof offGuidesReleasePayload>[0]> = {}) =>
        offGuidesReleasePayload({ payload: tile, nodeId: "n1", dropPending: false, tearOffOffered: true, inThisLayout: true, ...over });

    it("marks the pane's drag for the tear-off, keeping the rest of the payload", () => {
        expect(off()).toEqual({ ...tile, selfRelease: true });
        expect(isSelfRelease(off())).toBe(true);
    });

    it("leaves a release that has a drop to commit (a guide was under the pointer)", () => {
        expect(off({ dropPending: true })).toBeNull();
    });

    it("leaves a release once the red place is gone: the layout has shown a drop or the tear-off", () => {
        expect(off({ tearOffOffered: false })).toBeNull();
    });

    it("is not a drag from another window tab, another pane's drag, or a pane-tab or window-tab drag", () => {
        expect(off({ inThisLayout: false })).toBeNull();
        expect(off({ nodeId: "n2" })).toBeNull();
        expect(off({ nodeId: undefined })).toBeNull();
        expect(off({ payload: { kind: "pane-tab", node: { id: "n1" } } })).toBeNull();
        expect(off({ payload: null })).toBeNull();
    });
});
