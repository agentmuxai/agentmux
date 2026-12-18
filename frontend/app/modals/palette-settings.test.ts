// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The palette's settings entries (palette-settings.ts), built from a fixture
// index: the real index's aggregation is the Settings pane's own tests' concern;
// here the palette's reading of it is — the path detail, the dev-mode gate, the
// `opens` override, and opening at the setting's own row.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { settingsEntriesFrom } from "./palette-settings";
import { settingsPath, type SettingsIndexEntry } from "@/app/view/settings/settings-model";

const h = vi.hoisted(() => ({
    devMode: false,
    openDestination: vi.fn(async (..._args: unknown[]): Promise<unknown> => ({ outcome: "opened", label: "", blockId: "b1" })),
    showRefusal: vi.fn(),
}));

vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => h.devMode }));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: h.openDestination }));
vi.mock("@/app/deeplinks/refusal-notice", () => ({ showRefusal: h.showRefusal }));

beforeEach(() => {
    h.devMode = false;
    h.openDestination.mockClear();
    h.openDestination.mockResolvedValue({ outcome: "opened", label: "", blockId: "b1" });
    h.showRefusal.mockClear();
});

const volume: SettingsIndexEntry = {
    id: "sounds.volume",
    label: "Volume",
    section: "sounds",
    group: "Tool-call tones",
    keywords: ["loudness"],
};

describe("settings entries", () => {
    it("names the entry for its row, in the Settings group, with the path above the row as its detail", () => {
        const [entry] = settingsEntriesFrom([volume]);
        expect(entry.id).toBe("setting:sounds.volume");
        expect(entry.label).toBe("Volume");
        expect(entry.category).toBe("Settings");
        expect(entry.detail).toBe(settingsPath(volume).slice(0, -1).join(" › "));
        expect(entry.detail).toContain("Tool-call tones");
        expect(entry.keywords).toContain("loudness");
        expect(entry.keywords).toContain("sounds");
    });

    it("choosing an entry opens Settings at its section with the row revealed", async () => {
        const [entry] = settingsEntriesFrom([volume]);
        await entry.execute({ forceNew: false });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "settings", place: "section", values: { section: "sounds" }, anchor: "sounds.volume" },
            { source: { kind: "person", via: "palette" } },
        );
    });

    it("Shift+Enter (forceNew) opens the setting in a new pane", async () => {
        const [entry] = settingsEntriesFrom([volume]);
        await entry.execute({ forceNew: true });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "settings", place: "section", values: { section: "sounds" }, anchor: "sounds.volume" },
            { source: { kind: "person", via: "palette" }, target: { kind: "new" } },
        );
    });

    it("a refused open is shown with the setting's label, not dropped", async () => {
        const refused = { outcome: "refused", label: "", reason: { code: "not_allowed", text: "No." } };
        h.openDestination.mockResolvedValueOnce(refused);
        const [entry] = settingsEntriesFrom([volume]);
        await entry.execute({ forceNew: false });
        expect(h.showRefusal).toHaveBeenCalledWith(refused, "Volume");
    });

    it("a devOnly entry is available only while dev mode is on", () => {
        const [entry] = settingsEntriesFrom([{ ...volume, id: "advanced.trace", section: "advanced", devOnly: true }]);
        expect(entry.when?.()).toBe(false);
        h.devMode = true;
        expect(entry.when?.()).toBe(true);
    });

    it("an entry whose settings live in another pane runs its own opens instead", async () => {
        const opens = vi.fn();
        const [entry] = settingsEntriesFrom([{ ...volume, opens }]);
        await entry.execute({ forceNew: false });
        expect(opens).toHaveBeenCalledTimes(1);
        expect(h.openDestination).not.toHaveBeenCalled();
    });
});
