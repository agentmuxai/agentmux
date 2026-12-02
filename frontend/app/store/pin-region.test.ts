// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it } from "vitest";
import { resetPinRegion, workedPaneBlockId } from "./pin-region";

/** Two panes, each with something to focus and a body that takes no focus, and a tab pill outside both. */
function page(): void {
    document.body.innerHTML = `
        <button id="pill">Tab 2</button>
        <div data-blockid="pinned"><input id="pinned-input" /><p id="pinned-body">p</p></div>
        <div data-blockid="other"><input id="other-input" /><p id="other-body">o</p></div>`;
}

function press(id: string): void {
    document.getElementById(id)!.dispatchEvent(new Event("pointerdown", { bubbles: true }));
}

function focus(id: string): void {
    (document.getElementById(id) as HTMLElement).focus();
}

beforeEach(() => {
    page();
    (document.activeElement as HTMLElement | null)?.blur();
    resetPinRegion();
});

describe("workedPaneBlockId", () => {
    it("is the pane that holds the focused element", () => {
        focus("pinned-input");
        expect(workedPaneBlockId()).toBe("pinned");
        focus("other-input");
        expect(workedPaneBlockId()).toBe("other");
    });

    it("is the pane last pressed when focus fell to the body: a click on a pane's body", () => {
        press("pinned-body");
        expect(workedPaneBlockId()).toBe("pinned");
        press("other-body");
        expect(workedPaneBlockId()).toBe("other");
    });

    it("is none before the person touched a pane", () => {
        expect(workedPaneBlockId()).toBeNull();
    });

    it("lets the focused element win over an older press", () => {
        press("pinned-body");
        focus("other-input");
        expect(workedPaneBlockId()).toBe("other");
    });

    it("stays with the pane while the focus is on something outside every pane: a tab pill just clicked", () => {
        focus("pinned-input");
        press("pill");
        focus("pill");
        expect(workedPaneBlockId()).toBe("pinned");
    });
});
