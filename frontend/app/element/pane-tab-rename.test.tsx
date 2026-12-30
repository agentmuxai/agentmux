// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Renaming a pane tab by double-click shows the typed name at once, before the write comes back. It stands only
 * until the tab's real label moves, so a later rename by an agent or from the title bar shows in the tab too.
 */

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/block/blockframe", () => ({}));
vi.mock("@/app/store/global", () => ({ atoms: {}, MOS: {}, pushNotification: vi.fn() }));

import { createTabRename } from "./pane-chrome-hooks";

function tabWith(label: string) {
    let writes = Promise.resolve();
    const rename = vi.fn(() => writes);
    const [infos, setInfos] = createSignal(new Map<string, any>([["a", { label, rename }]]));
    const { labelOf, confirmRename } = createRoot(() => createTabRename(infos));
    const relabel = (next: string) => setInfos(new Map([["a", { label: next, rename }]]));
    const failNextWrite = () => (writes = Promise.reject(new Error("no")));
    return { labelOf, confirmRename, relabel, rename, failNextWrite };
}

describe("a pane tab renamed by double-click", () => {
    it("shows the typed name before the write comes back", async () => {
        const tab = tabWith("Old");
        await tab.confirmRename("a", "Foo");
        expect(tab.rename).toHaveBeenCalledWith("Foo");
        expect(tab.labelOf("a")).toBe("Foo");
    });

    it("follows the next rename once the write has landed", async () => {
        const tab = tabWith("Old");
        await tab.confirmRename("a", "Foo");
        tab.relabel("Foo");
        expect(tab.labelOf("a")).toBe("Foo");
        tab.relabel("Bar");
        expect(tab.labelOf("a")).toBe("Bar");
        // Back to the name it had before: still the real one.
        tab.relabel("Old");
        expect(tab.labelOf("a")).toBe("Old");
    });

    it("gives way to a label that changes to something else", async () => {
        const tab = tabWith("Old");
        await tab.confirmRename("a", "Foo");
        tab.relabel("Set by the agent");
        expect(tab.labelOf("a")).toBe("Set by the agent");
    });

    it("keeps the second name while the first write is still landing", async () => {
        const tab = tabWith("Old");
        await tab.confirmRename("a", "First");
        await tab.confirmRename("a", "Second");
        tab.relabel("First");
        expect(tab.labelOf("a")).toBe("Second");
        tab.relabel("Second");
        tab.relabel("Third");
        expect(tab.labelOf("a")).toBe("Third");
    });

    it("goes back to the real label when the write fails", async () => {
        const tab = tabWith("Old");
        tab.failNextWrite();
        await tab.confirmRename("a", "Foo");
        expect(tab.labelOf("a")).toBe("Old");
    });
});
