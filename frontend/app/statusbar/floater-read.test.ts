// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A floater's objects are read through the pinning atom, inside the reading computation.

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    data: {} as Record<string, unknown>,
    atom: vi.fn(),
    plain: vi.fn(),
}));

vi.mock("@/store/mos", () => ({
    getMuxObjectAtom: (oref: string) => {
        h.atom(oref);
        return () => h.data[oref];
    },
    getObjectValue: (oref: string) => {
        h.plain(oref);
        return h.data[oref];
    },
}));

import { readObject } from "./floater-read";

describe("readObject", () => {
    it("reads through the pinning atom, never the plain read that holds nothing", () => {
        h.data["window:w"] = { workspaceid: "ws" };
        const got = createRoot((dispose) => {
            const v = readObject<{ workspaceid: string }>("window:w");
            dispose();
            return v;
        });
        expect(got).toEqual({ workspaceid: "ws" });
        expect(h.atom).toHaveBeenCalledWith("window:w");
        expect(h.plain).not.toHaveBeenCalled();
    });

    it("says undefined for an object nobody has", () => {
        expect(readObject("tab:none")).toBeUndefined();
    });
});
