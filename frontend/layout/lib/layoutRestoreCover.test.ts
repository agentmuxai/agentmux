// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Ending a maximize is covered by one cover over the whole window tab, from whatever ends it. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { __resetTabSwitchCover, beginTabSwitchCover, tabSwitchCover } from "@/app/store/tab-switch-cover";
import { restoreBehindCover, toggleMaximize, unmaximizeToShow } from "./layoutRestoreCover";
import type { LayoutModel } from "./layoutModel";

const shown = vi.hoisted(() => ({ tab: "tab-1" }));
vi.mock("@/app/store/global", () => ({ atoms: { activeTabId: () => shown.tab } }));

/** A layout with `n1` maximized; a toggle of the maximized pane ends the maximize, of another one starts it. */
function maximized() {
    const model = {
        magnifiedNodeId: "n1" as string | undefined,
        treeState: { rootNode: { id: "root", children: [{ id: "n1" }, { id: "n2" }] } },
        tabAtom: () => ({ oid: "tab-1" }),
        magnifyNodeToggle: vi.fn((id: string, _setState?: boolean, _focused?: boolean) => {
            model.magnifiedNodeId = model.magnifiedNodeId === id ? undefined : id;
        }),
    };
    return { model, asModel: model as unknown as LayoutModel };
}

const afterTheFrame = () => vi.advanceTimersByTimeAsync(300);

describe("the cover over a maximize that ends", () => {
    beforeEach(() => {
        shown.tab = "tab-1";
        vi.useFakeTimers();
    });
    afterEach(() => {
        __resetTabSwitchCover();
        vi.useRealTimers();
    });

    it("is up in the press's own task; the change follows the frame, then the tab is waited for", async () => {
        const { model, asModel } = maximized();
        toggleMaximize(asModel, "n1");
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: null });
        expect(model.magnifyNodeToggle).not.toHaveBeenCalled();

        await afterTheFrame();
        expect(model.magnifyNodeToggle).toHaveBeenCalledExactlyOnceWith("n1");
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-1", waitShows: true });
    });

    it("a second press before the frame restores once, and does not maximize again", async () => {
        const { model, asModel } = maximized();
        toggleMaximize(asModel, "n1");
        toggleMaximize(asModel, "n1");
        await afterTheFrame();
        expect(model.magnifyNodeToggle).toHaveBeenCalledTimes(1);
        expect(model.magnifiedNodeId).toBeUndefined();
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-1" });
    });

    it("showing another pane ends the maximize in the same task, under the cover, without moving the focus", () => {
        const { model, asModel } = maximized();
        unmaximizeToShow(asModel, "n1");
        expect(model.magnifyNodeToggle).toHaveBeenCalledExactlyOnceWith("n1", true, false);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-1", waitShows: true });
    });

    it("a change that throws still leaves a cover that waits for the tab, so it lifts", async () => {
        const { asModel } = maximized();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        restoreBehindCover(asModel, "n1", () => {
            throw new Error("the layout refused");
        });
        await afterTheFrame();
        expect(tabSwitchCover()).toMatchObject({ target: "tab-1" });
        warn.mockRestore();
    });

    it.each([
        ["a maximize", () => {}, "n2"],
        ["a floating pane, which is not in the tree", (m: ReturnType<typeof maximized>["model"]) => (m.magnifiedNodeId = "floating"), "floating"],
        ["a tab that is not on screen", () => (shown.tab = "tab-2"), "n1"],
    ])("is not put up for %s: the change is made at once", (_name, arrange, nodeId) => {
        const { model, asModel } = maximized();
        arrange(model);
        toggleMaximize(asModel, nodeId);
        expect(model.magnifyNodeToggle).toHaveBeenCalledWith(nodeId);
        expect(tabSwitchCover().phase).toBe("hidden");
    });

    it("leaves a window-tab switch's own cover as it is", () => {
        const { model, asModel } = maximized();
        const gen = beginTabSwitchCover("tab-1");
        toggleMaximize(asModel, "n1");
        expect(model.magnifyNodeToggle).toHaveBeenCalledWith("n1");
        expect(tabSwitchCover()).toMatchObject({ gen, target: "tab-1" });
    });
});
