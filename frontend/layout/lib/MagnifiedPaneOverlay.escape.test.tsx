// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Escape restores a maximized pane only in the window tab that is showing, and only when nothing else used the key.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { WindowTabDisplayedProvider } from "@/app/workspace/window-tab-visibility";
import { MagnifiedPaneOverlay } from "./tilelayout-shared";

afterEach(cleanup);

function fakeModel() {
    const magnifyNodeToggle = vi.fn();
    return {
        magnifyNodeToggle,
        model: {
            magnifiedNodeIdAtom: () => "a",
            leafs: () => [],
            magnifyNodeToggle,
            magnifyMount: { _set: vi.fn() },
        } as never,
    };
}

const escape = (used = false) => {
    const e = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    if (used) e.preventDefault();
    window.dispatchEvent(e);
};

describe("Escape and a maximized pane", () => {
    it("restores it in the showing tab only", () => {
        const shown = fakeModel();
        const hidden = fakeModel();
        render(() => (
            <>
                <WindowTabDisplayedProvider value={() => true}>
                    <MagnifiedPaneOverlay layoutModel={shown.model} />
                </WindowTabDisplayedProvider>
                <WindowTabDisplayedProvider value={() => false}>
                    <MagnifiedPaneOverlay layoutModel={hidden.model} />
                </WindowTabDisplayedProvider>
            </>
        ));
        escape();
        expect(shown.magnifyNodeToggle).toHaveBeenCalledWith("a");
        expect(hidden.magnifyNodeToggle).not.toHaveBeenCalled();
    });

    it("leaves it when a picker used the key", () => {
        const shown = fakeModel();
        render(() => <MagnifiedPaneOverlay layoutModel={shown.model} />);
        escape(true);
        expect(shown.magnifyNodeToggle).not.toHaveBeenCalled();
    });
});
