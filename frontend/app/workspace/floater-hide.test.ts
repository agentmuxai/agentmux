// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hideFloater = vi.fn(() => Promise.resolve());
vi.mock("@/store/global", () => ({ getApi: () => ({ hideFloater }) }));
const invokeCommand = vi.fn((..._args: unknown[]) => Promise.resolve());
vi.mock("@/app/platform/ipc", () => ({ invokeCommand: (...args: unknown[]) => invokeCommand(...args) }));

import { floaterLabelOfThisPage, hideThisFloater, showThisFloater } from "./floater-hide";

function openAs(search: string) {
    window.history.replaceState({}, "", `/${search}`);
}

describe("hiding a floating window that is closing", () => {
    beforeEach(() => hideFloater.mockClear());
    afterEach(() => openAs(""));

    it("hides the floating window this page is, by its label", () => {
        openAs("?windowLabel=floating-ab12");
        expect(floaterLabelOfThisPage()).toBe("floating-ab12");
        hideThisFloater();
        expect(hideFloater).toHaveBeenCalledWith("floating-ab12");
    });

    it("never hides the main window or any other window", () => {
        for (const search of ["", "?windowLabel=main", "?windowLabel=window-1234"]) {
            openAs(search);
            expect(floaterLabelOfThisPage()).toBeNull();
            hideThisFloater();
        }
        expect(hideFloater).not.toHaveBeenCalled();
    });

    it("a failed hide is logged and does not throw", async () => {
        openAs("?windowLabel=floating-ab12");
        const error = vi.spyOn(console, "error").mockImplementation(() => {});
        hideFloater.mockImplementationOnce(() => Promise.reject(new Error("no window")));
        expect(() => hideThisFloater()).not.toThrow();
        await Promise.resolve();
        await Promise.resolve();
        expect(error).toHaveBeenCalled();
        error.mockRestore();
    });
});

describe("showing it again", () => {
    beforeEach(() => invokeCommand.mockClear());
    afterEach(() => openAs(""));

    it("asks the host to show this page's floating window, and no other window", () => {
        openAs("?windowLabel=window-1234");
        showThisFloater();
        expect(invokeCommand).not.toHaveBeenCalled();
        openAs("?windowLabel=floating-ab12");
        showThisFloater();
        expect(invokeCommand).toHaveBeenCalledWith("hide_floater", { label: "floating-ab12", show: true });
    });
});
