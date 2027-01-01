// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The palette's destination entries (palette-destinations.ts): the deep-link
// registry's views and enum places, listed once each. The coverage guard here
// is the spec's (§6): a view or place added to the registry is reachable from
// the palette, or this test fails naming it.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { destinationLabel, openableViews, paneViewOf } from "@/app/deeplinks/registry";
import type { DeepLinkPlace } from "@/app/deeplinks/registry-types";
import { t } from "@/app/i18n/i18n";
import { OPEN_COMMAND_FOR_VIEW } from "@/app/store/palette-open-commands";
import { destinationEntries } from "./palette-destinations";

const h = vi.hoisted(() => ({
    commands: [] as { id: string; hidden?: boolean }[],
    openDestination: vi.fn(async (..._args: unknown[]): Promise<unknown> => ({ outcome: "opened", label: "", blockId: "b1" })),
    showRefusal: vi.fn(),
}));

vi.mock("@/app/store/command-registry", () => ({
    commandRegistry: { all: () => h.commands },
}));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: h.openDestination }));
vi.mock("@/app/deeplinks/refusal-notice", () => ({ showRefusal: h.showRefusal }));

beforeEach(() => {
    h.commands = [];
    h.openDestination.mockClear();
    h.openDestination.mockResolvedValue({ outcome: "opened", label: "", blockId: "b1" });
    h.showRefusal.mockClear();
});

/** How many entries an all-enum (or literal) place expands to, or null when it needs a value only a list can give. */
function expansionCount(place: DeepLinkPlace): number | null {
    let count = 1;
    for (const segment of place.segments) {
        if (typeof segment === "string") continue;
        if (segment.kind !== "enum" || !segment.values) return null;
        count *= segment.values.length;
    }
    return count;
}

const ids = () => destinationEntries().map((e) => e.id);

describe("destination entries", () => {
    it("lists a view-level entry for every uncovered pane view that needs no place", () => {
        const listed = ids();
        for (const view of openableViews()) {
            if (view.prefix || view.requiresPlace || paneViewOf(view) === null) continue;
            expect(listed, `${view.id} has no view-level entry`).toContain(`dest:${view.id}::`);
        }
    });

    it("expands every enum place to one entry per value, with the full breadcrumb as its label", () => {
        const entries = destinationEntries();
        const connectors = entries.find((e) => e.id === "dest:connectors:section:section=assistants");
        expect(connectors, "Connectors › Assistants entry").toBeDefined();
        expect(connectors!.label).toBe(
            destinationLabel({ view: "connectors", place: "section", values: { section: "assistants" } }, t),
        );
        expect(connectors!.label).toContain("Connectors");
        expect(connectors!.label).toContain("Assistants");
    });

    it("covers every enum place of every view (the coverage guard)", () => {
        const listed = ids();
        for (const view of openableViews()) {
            if (view.prefix) continue;
            for (const place of view.places) {
                const expected = expansionCount(place);
                if (expected === null) continue;
                const got = listed.filter((id) => id.startsWith(`dest:${view.id}:${place.id}:`)).length;
                expect(got, `${view.id}/${place.id} expands to ${got}, want ${expected}`).toBe(expected);
            }
        }
    });

    it("opens no entry for a place that needs a value only a list can give, nor for a prefix view", () => {
        const listed = ids();
        for (const view of openableViews()) {
            for (const place of view.places) {
                if (expansionCount(place) !== null) continue;
                expect(listed.some((id) => id.startsWith(`dest:${view.id}:${place.id}:`)), `${view.id}/${place.id}`).toBe(false);
            }
            if (view.prefix) expect(listed.some((id) => id.startsWith(`dest:${view.id}:`))).toBe(false);
        }
    });

    it("reaches every place-requiring view by an entry or a hand command (the coverage guard)", () => {
        // A place-requiring view is reachable when it has an expandable place entry, or
        // when the palette has a real hand command that opens it. Use the production
        // open-command table, not a command invented for every view, so a newly added
        // place-requiring view with no enum place and no opener fails here.
        const placeViews = openableViews().filter((v) => !v.prefix && v.requiresPlace);
        const handIds = new Set<string>([
            ...Object.values(OPEN_COMMAND_FOR_VIEW),
            ...openableViews().flatMap((v) => (v.command ? [v.command] : [])),
        ]);
        h.commands = [...handIds].map((id) => ({ id }));
        const listed = ids();
        for (const view of placeViews) {
            const byEntry = listed.some((id) => id.startsWith(`dest:${view.id}:`) && !id.endsWith("::"));
            const opener = view.command ?? OPEN_COMMAND_FOR_VIEW[view.id] ?? `open:${view.id}`;
            const byCommand = handIds.has(opener);
            expect(byEntry || byCommand, `${view.id} is unreachable`).toBe(true);
        }
    });

    it("does not list a view a visible command already opens, but still lists its places", () => {
        h.commands = [{ id: "app:settings" }, { id: "open:kanban" }];
        const listed = ids();
        expect(listed).not.toContain("dest:settings::");
        expect(listed).not.toContain("dest:kanban::");
        expect(listed.some((id) => id.startsWith("dest:settings:section:"))).toBe(true);
        expect(listed.some((id) => id.startsWith("dest:kanban:pulls:"))).toBe(true);
    });

    it("a hidden command does not count as opening its view", () => {
        h.commands = [{ id: "open:kanban", hidden: true }];
        expect(ids()).toContain("dest:kanban::");
    });

    it("choosing an entry opens its destination as a person's palette pick", async () => {
        const entry = destinationEntries().find((e) => e.id === "dest:connectors:section:section=assistants")!;
        await entry.execute({ forceNew: false });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "connectors", place: "section", values: { section: "assistants" } },
            { source: { kind: "person", via: "palette" } },
        );
    });

    it("a refused open is shown with the destination's breadcrumb, not dropped", async () => {
        const refused = { outcome: "refused", label: "", reason: { code: "not_allowed", text: "No." } };
        h.openDestination.mockResolvedValueOnce(refused);
        const entry = destinationEntries().find((e) => e.id === "dest:connectors:section:section=assistants")!;
        await entry.execute({ forceNew: false });
        expect(h.showRefusal).toHaveBeenCalledWith(
            refused,
            destinationLabel({ view: "connectors", place: "section", values: { section: "assistants" } }, t),
        );
    });

    it("choosing an entry with forceNew opens it in a new pane", async () => {
        const entry = destinationEntries().find((e) => e.id === "dest:kanban:pulls:")!;
        await entry.execute({ forceNew: true });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "kanban", place: "pulls", values: {} },
            { source: { kind: "person", via: "palette" }, target: { kind: "new" } },
        );
    });
});
