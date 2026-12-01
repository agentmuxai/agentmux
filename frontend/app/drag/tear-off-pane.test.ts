// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Tearing a whole pane out of the window into a floating window: the one sequence the three platform monitors
// share (measure, move the blocks, open the window, then drop the pane from the layout or put it back), driven
// here through every branch with a fake host API and a fake backend.

import { beforeEach, describe, expect, it, vi } from "vitest";

const { svc, openFloatingPane, rollBack, removeTornOff, state, steps } = vi.hoisted(() => ({
    svc: { TearOffBlock: vi.fn() },
    openFloatingPane: vi.fn(),
    rollBack: vi.fn(),
    removeTornOff: vi.fn(),
    state: { model: {} as unknown, slept: [] as number[] },
    steps: [] as string[],
}));

vi.mock("@/app/store/services", () => ({ WorkspaceService: svc }));
vi.mock("@/store/global", () => ({ getApi: () => ({ windows: { openFloatingPane } }) }));
vi.mock("@/layout/lib/layoutModelHooks", () => ({ getLayoutModelForStaticTab: () => state.model }));
vi.mock("./pane-tearoff", () => ({
    rollBackPaneTearOff: (...a: unknown[]) => rollBack(...a),
    removeTornOffPane: (...a: unknown[]) => removeTornOff(...a),
}));
vi.mock("./tear-off-pool-helper", () => ({ measureSourcePaneSize: () => ({ width: 720, height: 480 }) }));
vi.mock("@/util/util", () => ({
    sleep: (ms: number) => {
        state.slept.push(ms);
        return Promise.resolve();
    },
}));

import { openFloatingPaneWindow } from "./floating-pane-open";
import { tearOffPane, type PaneTearOffRequest } from "./tear-off-pane";

const pane = { blockId: "b", members: ["a", "b", "c"] };

const request = (extra: Partial<PaneTearOffRequest> = {}): PaneTearOffRequest => ({
    pane,
    sourceTabId: "tab-src",
    sourceWsId: "ws-src",
    screenX: 900,
    screenY: 700,
    ...extra,
});

const closing = () => Promise.reject(new Error("a pane is currently closing; retry shortly"));
const broken = () => Promise.reject(new Error("no such window"));

beforeEach(() => {
    vi.clearAllMocks();
    state.model = { id: "layout" };
    state.slept.length = 0;
    steps.length = 0;
    svc.TearOffBlock.mockImplementation(async () => {
        steps.push("move");
        return "ws-new";
    });
    openFloatingPane.mockImplementation(async () => {
        steps.push("open");
    });
    rollBack.mockResolvedValue(true);
});

describe("tearOffPane", () => {
    it("moves every tab of the pane, opens the window at the pane's size, then drops the pane from the layout", async () => {
        expect(await tearOffPane(request())).toBe("torn-off");
        expect(svc.TearOffBlock).toHaveBeenCalledWith("b", "tab-src", "ws-src", true, ["a", "b", "c"]);
        // With no source window named (macOS), the host is told none; with no picture, none is sent.
        expect(openFloatingPane.mock.calls).toEqual([
            [{ pane_id: "b", workspace_id: "ws-new", x: 900, y: 700, width: 720, height: 480 }],
        ]);
        expect(removeTornOff).toHaveBeenCalledWith(state.model, ["a", "b", "c"]);
        expect(rollBack).not.toHaveBeenCalled();
        expect(steps).toEqual(["move", "open"]);
    });

    it("names the source window when the platform has one, null included", async () => {
        await tearOffPane(request({ sourceWindowLabel: "main" }));
        await tearOffPane(request({ sourceWindowLabel: null }));
        expect(openFloatingPane.mock.calls[0][0]).toMatchObject({ source_window_label: "main" });
        expect(openFloatingPane.mock.calls[1][0]).toHaveProperty("source_window_label", null);
    });

    it("starts the pane's picture before the move, and runs the pre-open step between the move and the window", async () => {
        const result = await tearOffPane(
            request({
                sourceWindowLabel: "main",
                takeSnapshot: async () => {
                    steps.push("picture");
                    return "jpeg-bytes";
                },
                beforeOpen: async () => {
                    steps.push("before-open");
                },
            })
        );
        expect(result).toBe("torn-off");
        expect(steps).toEqual(["picture", "move", "before-open", "open"]);
        expect(openFloatingPane.mock.calls[0][0]).toMatchObject({ snapshot: "jpeg-bytes", source_window_label: "main" });
    });

    it("stops when the backend returns no workspace: no window, nothing removed, nothing to roll back", async () => {
        svc.TearOffBlock.mockResolvedValue("");
        expect(await tearOffPane(request())).toBe("failed");
        expect(openFloatingPane).not.toHaveBeenCalled();
        expect(removeTornOff).not.toHaveBeenCalled();
        expect(rollBack).not.toHaveBeenCalled();
    });

    it("waits once and tries again while a pane is still closing", async () => {
        openFloatingPane.mockImplementationOnce(closing);
        expect(await tearOffPane(request())).toBe("torn-off");
        expect(state.slept).toEqual([350]);
        expect(openFloatingPane).toHaveBeenCalledTimes(2);
        expect(openFloatingPane.mock.calls[1]).toEqual(openFloatingPane.mock.calls[0]);
        expect(removeTornOff).toHaveBeenCalledTimes(1);
    });

    it("puts the pane back when the window does not open after the wait, and leaves the layout alone", async () => {
        openFloatingPane.mockImplementation(closing);
        expect(await tearOffPane(request())).toBe("rolled-back");
        expect(openFloatingPane).toHaveBeenCalledTimes(2);
        expect(rollBack).toHaveBeenCalledWith(pane, "ws-new", "tab-src", "ws-src");
        expect(removeTornOff).not.toHaveBeenCalled();
    });

    it("puts the pane back at once on any other failure", async () => {
        openFloatingPane.mockImplementation(broken);
        expect(await tearOffPane(request())).toBe("rolled-back");
        expect(openFloatingPane).toHaveBeenCalledTimes(1);
        expect(state.slept).toEqual([]);
        expect(rollBack).toHaveBeenCalledTimes(1);
    });

    it("tries once more without the picture when the window fails with one", async () => {
        openFloatingPane.mockImplementationOnce(broken);
        expect(await tearOffPane(request({ takeSnapshot: async () => "jpeg-bytes" }))).toBe("torn-off");
        expect(openFloatingPane).toHaveBeenCalledTimes(2);
        expect(openFloatingPane.mock.calls[0][0].snapshot).toBe("jpeg-bytes");
        expect(openFloatingPane.mock.calls[1][0].snapshot).toBeUndefined();
        expect(rollBack).not.toHaveBeenCalled();
    });

    it("says so when the pane could not be put back either", async () => {
        openFloatingPane.mockImplementation(broken);
        rollBack.mockResolvedValue(false);
        expect(await tearOffPane(request())).toBe("failed");
    });

    it("has no layout to tidy when the showing tab has none", async () => {
        state.model = undefined;
        expect(await tearOffPane(request())).toBe("torn-off");
        expect(removeTornOff).not.toHaveBeenCalled();
    });
});

describe("openFloatingPaneWindow: the one retry policy", () => {
    const args = { pane_id: "b", workspace_id: "ws-new" };

    it("opens once when the host takes it", async () => {
        expect(await openFloatingPaneWindow(args)).toBe(true);
        expect(openFloatingPane).toHaveBeenCalledTimes(1);
    });

    it("gives up after one wait when a pane is still closing", async () => {
        openFloatingPane.mockImplementation(closing);
        expect(await openFloatingPaneWindow(args)).toBe(false);
        expect(openFloatingPane).toHaveBeenCalledTimes(2);
        expect(state.slept).toEqual([350]);
    });

    it("gives the attempt without the picture the same wait for a closing pane", async () => {
        openFloatingPane.mockImplementationOnce(broken).mockImplementationOnce(closing);
        expect(await openFloatingPaneWindow({ ...args, snapshot: "jpeg-bytes" })).toBe(true);
        expect(openFloatingPane).toHaveBeenCalledTimes(3);
        expect(openFloatingPane.mock.calls.map((c) => c[0].snapshot)).toEqual(["jpeg-bytes", undefined, undefined]);
        expect(state.slept).toEqual([350]);
    });
});
