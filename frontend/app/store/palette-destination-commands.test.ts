// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The palette's place entries are the deep-link registry's (SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md §4.1). */

import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    openView: vi.fn((_view: string, _via?: string) => Promise.resolve()),
    openPane: vi.fn((_def: unknown, _forceNew?: boolean) => Promise.resolve()),
    singletons: new Set(["settings", "vault", "connectors", "memory", "kanban", "swarm"]),
}));
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: h.openView }));
vi.mock("@/app/store/palette-open-pane", () => ({ openPane: h.openPane }));
vi.mock("@/app/store/widget-singleton", () => ({ isSingletonView: (v: string) => h.singletons.has(v) }));

import { openableViews } from "@/app/deeplinks/registry";
import { t } from "@/app/i18n/i18n";
import { DESTINATION_GROUP, destinationCommands } from "./palette-destination-commands";

afterEach(() => {
    h.openView.mockClear();
    h.openPane.mockClear();
});

const byId = (id: string) => destinationCommands().find((c) => c.id === id)!;

describe("the palette's place entries", () => {
    it("are one per view the registry gives a command, with its id, icon and keywords, reading Open <name> in the Open group", () => {
        const views = openableViews().filter((v) => v.command);
        const entries = destinationCommands();
        expect(entries.map((e) => e.id)).toEqual(views.map((v) => v.command));
        for (const [i, view] of views.entries()) {
            expect(entries[i].label).toBe(`Open ${t(view.labelKey)}`);
            expect(entries[i].category).toBe(DESTINATION_GROUP);
            expect(entries[i].icon).toBe(view.icon);
            expect(entries[i].keywords ?? "").toBe((view.keywords ?? []).join(" "));
        }
        expect(entries.map((e) => e.id)).toEqual(
            expect.arrayContaining(["app:settings", "open:vault", "app:connectors", "app:memory", "open:kanban", "open:swarm", "open:sysinfo", "open:files"])
        );
    });

    it("keep the words people found them by", () => {
        expect(byId("app:settings").keywords).toContain("configure");
        expect(byId("open:vault").keywords).toContain("lock");
        expect(byId("app:connectors").keywords).toContain("sign in");
        expect(byId("app:memory").keywords).toContain("skills");
    });

    it("bring back a pane already open through the resolver, as the person's open from the palette", async () => {
        await byId("open:vault").execute();
        expect(h.openView).toHaveBeenCalledWith("vault", "palette");
        expect(h.openPane).not.toHaveBeenCalled();
    });

    it("make a new pane on Shift, and always for a view that is no singleton", async () => {
        await byId("open:kanban").execute({ forceNew: true });
        expect(h.openPane).toHaveBeenLastCalledWith({ meta: { view: "kanban" } }, true);
        await byId("open:files").execute();
        expect(h.openPane).toHaveBeenLastCalledWith({ meta: { view: "files" } }, true);
        expect(h.openView).not.toHaveBeenCalled();
    });
});
