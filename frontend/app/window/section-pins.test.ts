// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** "Pin this section to the widget bar" (section-pins.ts): the section's entry is found or added,
 *  then pinned, and a pinned one offers to unpin. */

import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

let config: { widgets: Record<string, WidgetConfigType>; settings: Record<string, unknown> };
vi.mock("@/store/global", () => ({ atoms: { fullConfigAtom: () => config } }));
const { sectionEntry, setConfig } = vi.hoisted(() => ({
    sectionEntry: vi.fn(async (_c: unknown, req: { view: string; section: string }) => ({
        key: `section@${req.view}-${req.section.replace("/", "-")}`,
    })),
    setConfig: vi.fn(async (_c: unknown, _patch: unknown) => {}),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { WidgetsSectionEntryCommand: sectionEntry, SetConfigCommand: setConfig } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DRONE_SECTIONS } from "@/app/view/drone/drone-sections";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { pinSection, sectionEntryKey, sectionPinMenuItems, shownSections } from "./section-pins";

let unregister = () => {};
let unregisterBoard = () => {};
beforeAll(() => {
    // Drone, which keeps Warden as an alias, with its two sections.
    unregister = registerPaneTab({
        apiVersion: 1,
        view: "drone",
        aliases: ["workflows", "warden"],
        label: "Drone",
        icon: "diagram-project",
        sections: DRONE_SECTIONS,
        create: () => ({ component: () => null }),
    });
    // A board with nested sections, to exercise a section's own section.
    unregisterBoard = registerPaneTab({
        apiVersion: 1,
        view: "test-board",
        label: "Board",
        icon: "table-columns",
        sections: {
            default: "host",
            items: [
                { id: "jobs", label: "Jobs", icon: "table-columns" },
                {
                    id: "vault",
                    label: "Vault",
                    icon: "lock",
                    sections: { default: "personal", items: [{ id: "personal", label: "Personal data", icon: "id-card" }, { id: "cards", label: "Cards and banks", icon: "credit-card" }] },
                },
                { id: "host", label: "Host", icon: "server" },
                { id: "lan", label: "LAN", icon: "network-wired" },
            ],
        },
        create: () => ({ component: () => null }),
    });
});
afterAll(() => {
    unregister();
    unregisterBoard();
});

const doc: WidgetConfigType = { label: "Drone", blockdef: { meta: { view: "drone" } } };
const jobs: WidgetConfigType = { label: "Runs", section: "jobs", blockdef: { meta: { view: "drone", "drone:section": "jobs" } as any } };
// An old section@warden-jobs entry as srv resolves it: Drone (Drones default), under its old key.
const oldJobs: WidgetConfigType = {
    label: "Runs",
    section: "jobs",
    blockdef: { meta: { view: "drone", "drone:section": "jobs" } as any },
};
const cards: WidgetConfigType = {
    label: "Cards",
    section: "vault/cards",
    blockdef: { meta: { view: "test-board", "test-board:section": "vault", "vault:section": "cards" } as unknown as MetaType },
};

beforeEach(() => {
    config = { widgets: { "defwidget@drone": doc, "section@drone-jobs": jobs, "defwidget@board-cards": cards }, settings: { "widget:pinned": ["drone"] } };
    sectionEntry.mockClear();
    setConfig.mockClear();
});

describe("pinning a section to the widget bar", () => {
    it("names the section a pane shows, and a section's own section too", () => {
        expect(shownSections({ view: "drone" }).map((s) => s.path)).toEqual(["drones"]);
        expect(shownSections({ view: "drone", "drone:section": "jobs" }).map((s) => [s.path, s.label])).toEqual([["drones", "Drones"]]);
        expect(shownSections({ view: "drone", "drone:section": "runs" }).map((s) => s.label)).toEqual(["Runs"]);
        expect(shownSections({ view: "drone", "drone:section": "drones" }).map((s) => s.label)).toEqual(["Drones"]);
        expect(shownSections({ view: "warden" }).map((s) => s.path)).toEqual(["drones"]);
        expect(shownSections({ view: "test-board", "test-board:section": "vault", "vault:section": "cards" }).map((s) => [s.path, s.label])).toEqual([
            ["vault", "Vault"],
            ["vault/cards", "Cards and banks"],
        ]);
        expect(shownSections({ view: "term" })).toEqual([]);
    });

    it("finds the entry that opens exactly that section, and only that one", () => {
        const [drones] = shownSections({ view: "drone", "drone:section": "drones" });
        const [runs] = shownSections({ view: "drone", "drone:section": "runs" });
        // The old section@drone-jobs entry resolves to Drones and keeps its key.
        expect(sectionEntryKey(drones, config.widgets)).toBe("section@drone-jobs");
        expect(sectionEntryKey(runs, config.widgets)).toBeUndefined();
    });

    it("finds an old section@warden-jobs entry and keeps its key", async () => {
        config.widgets["section@warden-jobs"] = oldJobs;
        delete config.widgets["section@drone-jobs"];
        const [drones] = shownSections({ view: "drone", "drone:section": "drones" });
        expect(sectionEntryKey(drones, config.widgets)).toBe("section@warden-jobs");
        await pinSection(drones);
        expect(sectionEntry).not.toHaveBeenCalled();
        expect(setConfig).toHaveBeenCalledWith({}, { "widget:pinned": ["drone", "section@warden-jobs"] });
    });

    it("pins an existing entry without adding one", async () => {
        const [drones] = shownSections({ view: "drone", "drone:section": "drones" });
        await pinSection(drones);
        expect(sectionEntry).not.toHaveBeenCalled();
        expect(setConfig).toHaveBeenCalledWith({}, { "widget:pinned": ["drone", "section@drone-jobs"] });
    });

    it("pins a new Runs section by a section@drone-runs entry", async () => {
        delete config.widgets["section@drone-jobs"];
        const [runs] = shownSections({ view: "drone", "drone:section": "runs" });
        await pinSection(runs);
        expect(sectionEntry).toHaveBeenCalledWith({}, { view: "drone", section: "runs", label: "Runs", icon: "calendar-check" });
        expect(setConfig).toHaveBeenCalledWith({}, { "widget:pinned": ["drone", "section@drone-runs"] });
    });

    it("adds an entry through srv when none opens the section, then pins it by its key", async () => {
        delete config.widgets["defwidget@board-cards"];
        const [, cardsSection] = shownSections({ view: "test-board", "test-board:section": "vault", "vault:section": "cards" });
        await pinSection(cardsSection);
        expect(sectionEntry).toHaveBeenCalledWith({}, { view: "test-board", section: "vault/cards", label: "Cards and banks", icon: "credit-card" });
        expect(setConfig).toHaveBeenCalledWith({}, { "widget:pinned": ["drone", "section@test-board-vault-cards"] });
    });

    it("shows an entry the user had hidden when pinning it", async () => {
        config.settings["widget:hidden"] = ["section@drone-jobs"];
        const [drones] = shownSections({ view: "drone", "drone:section": "drones" });
        expect(sectionPinMenuItems({ view: "drone", "drone:section": "drones" }).map((i) => i.label)).toEqual(["Pin “Drones” to bar"]);
        await pinSection(drones);
        expect(setConfig).toHaveBeenCalledWith({}, { "widget:hidden": null, "widget:pinned": ["drone", "section@drone-jobs"] });
    });

    it("draws the pin icon on Pin and the unpin icon on Unpin", () => {
        const icons = (section: string) => sectionPinMenuItems({ view: "drone", "drone:section": section }).map((i) => i.icon);
        expect(icons("runs")).toEqual(["thumbtack"]);
        expect(icons("drones")).toEqual(["thumbtack"]);
        config.settings["widget:pinned"] = ["drone", "section@drone-jobs"];
        expect(icons("drones")).toEqual(["thumbtack-slash"]);
    });

    it("offers to unpin a section whose entry is pinned", () => {
        config.settings["widget:pinned"] = ["drone", "section@drone-jobs"];
        expect(sectionPinMenuItems({ view: "drone", "drone:section": "drones" }).map((i) => i.label)).toEqual(["Unpin “Drones” from bar"]);
        expect(sectionPinMenuItems({ view: "drone", "drone:section": "runs" }).map((i) => i.label)).toEqual(["Pin “Runs” to bar"]);
        expect(sectionPinMenuItems({ view: "term" })).toEqual([]);
    });
});
