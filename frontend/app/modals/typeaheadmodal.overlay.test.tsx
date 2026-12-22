// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The picker (a connection, a path) is drawn over its pane. Over a browser pane the page is a native surface above
 * the DOM, so the picker must register its box as a pane overlay, with the keyboard, on every platform: the
 * automatic `data-pane-overlay` discovery only runs on Windows.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    registered: [] as Array<{ getEl: () => HTMLElement | null | undefined; opts?: { keys?: boolean } }>,
}));

vi.mock("@/app/platform/pane-overlay", () => ({
    usePaneOverlay: (getEl: () => HTMLElement | null | undefined, opts?: { keys?: boolean }) => {
        h.registered.push({ getEl, opts });
    },
}));
vi.mock("@/util/focusutil", () => ({ focusOnOpen: vi.fn() }));
vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

import { TypeAheadModal } from "./typeaheadmodal";

afterEach(() => {
    cleanup();
    h.registered = [];
    document.body.innerHTML = "";
});

describe("the picker as a pane overlay", () => {
    it("registers its own box with the keyboard, once, and not the backdrop", () => {
        const block = document.createElement("div");
        document.body.appendChild(block);
        const anchor = document.createElement("div");
        block.appendChild(anchor);
        render(() => (
            <TypeAheadModal anchorRef={{ current: anchor }} blockRef={{ current: block }} suggestions={[]} />
        ));
        expect(h.registered).toHaveLength(1);
        expect(h.registered[0].opts?.keys).toBe(true);
        const el = h.registered[0].getEl();
        expect(el?.classList.contains("type-ahead-modal")).toBe(true);
        expect(el?.classList.contains("type-ahead-modal-backdrop")).toBe(false);
    });
});
