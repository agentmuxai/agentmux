// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    setModalOpen: vi.fn(() => Promise.resolve()),
    getWindowLabel: vi.fn(() => Promise.resolve("main")),
    windows: true,
    floatCap: true,
}));

vi.mock("@/util/app-api", () => ({
    getApi: () => ({ getWindowLabel: h.getWindowLabel, windows: { setModalOpen: h.setModalOpen } }),
}));
vi.mock("@/util/host-caps", () => ({ hostHas: () => h.floatCap }));
vi.mock("@/util/platformutil", () => ({ isWindows: () => h.windows }));

import { holdFloatersBelowModal } from "./modal-floaters";

const flush = () => new Promise((r) => setTimeout(r, 0));

describe("holdFloatersBelowModal", () => {
    beforeEach(() => {
        h.setModalOpen.mockClear();
        h.windows = true;
        h.floatCap = true;
    });

    it("tells the host at the first modal and at the last, not at each", async () => {
        const a = holdFloatersBelowModal();
        const b = holdFloatersBelowModal();
        await flush();
        expect(h.setModalOpen.mock.calls).toEqual([["main", true]]);
        a();
        await flush();
        expect(h.setModalOpen).toHaveBeenCalledTimes(1);
        b();
        await flush();
        expect(h.setModalOpen.mock.calls).toEqual([["main", true], ["main", false]]);
    });

    it("counts a release once", async () => {
        const a = holdFloatersBelowModal();
        const b = holdFloatersBelowModal();
        a();
        a();
        b();
        await flush();
        expect(h.setModalOpen.mock.calls).toEqual([["main", true], ["main", false]]);
    });

    it("asks for the window label again after a lookup failed", async () => {
        const error = vi.spyOn(console, "error").mockImplementation(() => {});
        // A fresh copy of the module: the other tests already cached the label.
        vi.resetModules();
        const fresh = await import("./modal-floaters");
        h.getWindowLabel.mockImplementationOnce(() => Promise.reject(new Error("not yet")));
        fresh.holdFloatersBelowModal()();
        await flush();
        expect(h.setModalOpen).not.toHaveBeenCalled();
        fresh.holdFloatersBelowModal()();
        await flush();
        expect(h.setModalOpen.mock.calls).toEqual([["main", true], ["main", false]]);
        error.mockRestore();
    });

    it("says nothing where a floater cannot be set to stay on top", async () => {
        h.windows = false;
        holdFloatersBelowModal()();
        h.windows = true;
        h.floatCap = false;
        holdFloatersBelowModal()();
        await flush();
        expect(h.setModalOpen).not.toHaveBeenCalled();
    });
});
