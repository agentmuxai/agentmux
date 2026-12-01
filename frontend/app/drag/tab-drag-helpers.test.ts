// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ windows: false, calls: [] as string[] }));

vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isWindows: () => hub.windows,
}));
vi.mock("@atlaskit/pragmatic-drag-and-drop/prevent-unhandled", () => ({
    preventUnhandled: { start: () => hub.calls.push("start"), stop: () => hub.calls.push("stop") },
}));

import { beginDrag, endDrag, session } from "./drag-session";
import { markEscapeDuringDrag, snapBack } from "./tab-drag-helpers";

const escape = () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));

beforeEach(() => {
    hub.windows = false;
    hub.calls = [];
    beginDrag("pane-tab", { nodeId: "n1", tabId: "tab-1" });
});
afterEach(() => endDrag("cancel"));

describe("snapBack", () => {
    it("is suppressed for the drag and restored after it, off Windows", () => {
        snapBack.suppress();
        snapBack.restore();
        expect(hub.calls).toEqual(["start", "stop"]);
    });

    it("is left alone on Windows, where the tear-off depends on it", () => {
        hub.windows = true;
        snapBack.suppress();
        snapBack.restore();
        expect(hub.calls).toEqual([]);
    });
});

describe("markEscapeDuringDrag", () => {
    it("marks the drag escaped on Escape, until it is stopped", () => {
        const stop = markEscapeDuringDrag();
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
        expect(session()?.escaped).toBeFalsy();
        escape();
        expect(session()?.escaped).toBe(true);
        stop();
        endDrag("cancel");
        beginDrag("pane-tab", { nodeId: "n1", tabId: "tab-1" });
        escape();
        expect(session()?.escaped).toBeFalsy();
    });

    it("marks nothing while its condition does not hold", () => {
        let dragging = false;
        const stop = markEscapeDuringDrag(() => dragging);
        escape();
        expect(session()?.escaped).toBeFalsy();
        dragging = true;
        escape();
        expect(session()?.escaped).toBe(true);
        stop();
    });

    it("hears the key before the page's own handlers can stop it", () => {
        const stop = markEscapeDuringDrag();
        const swallow = (e: Event) => e.stopPropagation();
        document.body.addEventListener("keydown", swallow);
        document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        document.body.removeEventListener("keydown", swallow);
        expect(session()?.escaped).toBe(true);
        stop();
    });
});
