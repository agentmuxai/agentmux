// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Settings › Advanced › Conversation history: the rows that open Mind at its Conversation history tab
 * (where history is kept and for how long) and the Move in pane (bringing another tool's history in). Both
 * are in Settings search and are buttons in the section.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ open: vi.fn(), moveIn: vi.fn() }));

vi.mock("@/app/store/section-panes", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/section-panes")>()),
    openMemory: h.open,
}));
vi.mock("@/app/view/move-in/open-move-in", () => ({ openMoveIn: h.moveIn }));
vi.mock("@/app/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [settings] = createSignal<unknown>({});
    return { settingsAtom: settings };
});

import { SETTINGS_INDEX, searchSettings } from "../settings-index";
import { HistoryGroup } from "./advanced-section-parts";

afterEach(() => {
    cleanup();
    h.open.mockClear();
    h.moveIn.mockClear();
});

describe("the history storage row", () => {
    it("is found by search, and choosing it opens Mind at Conversation history instead of showing a row", async () => {
        for (const query of ["where history is kept", "disk space", "retention"]) {
            const hit = searchSettings(SETTINGS_INDEX, query).find((e) => e.id === "advanced.history_storage");
            expect(hit, query).toBeDefined();
        }
        SETTINGS_INDEX.find((e) => e.id === "advanced.history_storage")!.opens!();
        await vi.waitFor(() => expect(h.open).toHaveBeenCalledWith("conversation-history"));
    });

    it("is a button in the Advanced section that does the same", async () => {
        const { getByRole, container } = render(() => <HistoryGroup />);
        expect(container.querySelector('[id="setting-advanced.history_storage"]')).not.toBeNull();
        fireEvent.click(getByRole("button", { name: "Open Storage" }));
        await vi.waitFor(() => expect(h.open).toHaveBeenCalledWith("conversation-history"));
    });
});

describe("the move in row", () => {
    it("is found by search, and choosing it opens the Move in pane instead of showing a row", async () => {
        for (const query of ["move in", "bring your history in", "import history", "migrate"]) {
            const hit = searchSettings(SETTINGS_INDEX, query).find((e) => e.id === "advanced.move_in");
            expect(hit, query).toBeDefined();
        }
        SETTINGS_INDEX.find((e) => e.id === "advanced.move_in")!.opens!();
        await vi.waitFor(() => expect(h.moveIn).toHaveBeenCalled());
    });

    it("is a button in the Advanced section that does the same", async () => {
        const { getByRole, container } = render(() => <HistoryGroup />);
        expect(container.querySelector('[id="setting-advanced.move_in"]')).not.toBeNull();
        fireEvent.click(getByRole("button", { name: "Open Move in" }));
        await vi.waitFor(() => expect(h.moveIn).toHaveBeenCalled());
    });
});
