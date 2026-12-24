// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    emit: (_event: unknown) => {},
    setOpenWindowLabelsAtom: vi.fn(),
    setOpenWindowEntriesAtom: vi.fn(),
    setOpenFloatingPaneEntriesAtom: vi.fn(),
    setWindowCountAtom: vi.fn(),
}));
vi.mock("@/app/store/global", () => h);
vi.mock("@/util/app-api", () => ({ getApi: () => ({ listWindowInstances: () => Promise.resolve([]) }) }));
vi.mock("@/util/launcher-events", async () => {
    const { createSignal } = await import("solid-js");
    const [event, setEvent] = createSignal<unknown>(null, { equals: false });
    h.emit = setEvent;
    return { launcherEvent: event, launcherEventVersion: () => 0, launcherEventGapSeq: () => 0 };
});

import { reconcileKnownEntriesFromSnapshot, startLauncherEventReducer } from "./launcher-event-store";

const floaters = () => h.setOpenFloatingPaneEntriesAtom.mock.calls.at(-1)?.[0];

describe("a floater on a launcher that is never told it closed", () => {
    it("goes when its id is taken away, and a snapshot that still lists it does not bring it back", () => {
        vi.useFakeTimers();
        createRoot(() => startLauncherEventReducer());
        h.emit({ event: "backend_window_id_registered", label: "floating-9", window_id: "w-f9" });
        expect(floaters()).toEqual([{ label: "floating-9", windowId: "w-f9" }]);

        h.emit({ event: "backend_window_id_unregistered", label: "floating-9" });
        expect(floaters()).toEqual([]);

        h.emit({ event: "backend_window_id_registered", label: "floating-9", window_id: "w-pool" });
        reconcileKnownEntriesFromSnapshot([{ label: "floating-9", windowId: null }]);
        expect(floaters()).toEqual([]);

        h.emit({ event: "window_opened", label: "floating-9" });
        expect(floaters()).toEqual([{ label: "floating-9", windowId: null }]);
        vi.useRealTimers();
    });
});
