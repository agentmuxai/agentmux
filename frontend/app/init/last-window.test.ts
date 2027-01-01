// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A new window opened while no window is (AgentMux stayed in the tray after
// its last window closed) brings that window back (SPEC_WORKSPACES_2026_10_23.md §2).

import { describe, expect, it } from "vitest";
import { otherMainWindows, restoresLastWindow } from "./last-window";

const plain = { windowIds: [] as string[], requestedWorkspaceId: "", view: null, reattached: false };

describe("restoresLastWindow", () => {
    it("restores when no window is open", () => {
        expect(restoresLastWindow(plain)).toBe(true);
        expect(restoresLastWindow({ ...plain, windowIds: undefined })).toBe(true);
    });

    it("opens the default panes beside an open window, as New Window does", () => {
        expect(restoresLastWindow({ ...plain, windowIds: ["w1"] })).toBe(false);
        expect(restoresLastWindow({ ...plain, windowIds: ["w1"], otherLiveWindows: 1 })).toBe(false);
    });

    it("goes by the host's open windows: srv can still list the one just closed", () => {
        expect(restoresLastWindow({ ...plain, windowIds: ["closing"], otherLiveWindows: 0 })).toBe(true);
        expect(restoresLastWindow({ ...plain, windowIds: ["closing"], otherLiveWindows: null })).toBe(false);
    });

    it("opens what it was asked for: given contents, or a pane of its own", () => {
        expect(restoresLastWindow({ ...plain, requestedWorkspaceId: "ws-1" })).toBe(false);
        expect(restoresLastWindow({ ...plain, view: "sysinfo" })).toBe(false);
    });

    it("doesn't count a floating pane as an open window", () => {
        const open = [{ label: "me" }, { label: "floating-1" }, { label: "window-2" }];
        expect(otherMainWindows(open, "me")).toEqual([{ label: "window-2" }]);
        expect(otherMainWindows(open.slice(0, 2), "me")).toEqual([]);
    });

    it("keeps its own window on a reload", () => {
        expect(restoresLastWindow({ ...plain, reattached: true })).toBe(false);
    });

    it("does not restore an old session when a reload requested a deleted workspace", () => {
        expect(restoresLastWindow({ ...plain, requestedWorkspaceId: "deleted-workspace" })).toBe(false);
    });

    it("restores a reload with no requested workspace when no window is open", () => {
        expect(restoresLastWindow({ ...plain, reattached: false })).toBe(true);
    });
});
