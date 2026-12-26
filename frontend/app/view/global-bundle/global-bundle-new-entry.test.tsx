// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Add memory in Memory > Global: once the new entry is saved its view opens on it, and it must never say the memory
 * no longer exists. The view is opened over an id, so the list that has the id has to be loaded first.
 */

import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { t } from "@/app/i18n/i18n";
import type { Bundle } from "@/app/store/rpc-api";

const h = vi.hoisted(() => ({
    rows: [] as unknown[],
    atReorder: null as null | (() => unknown),
    reorderSaw: undefined as unknown,
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListBundlesCommand: async () => [...h.rows],
        GetClaudeGlobalConfigCommand: async () => ({ path: "", content: null, exists: false }),
        GlobalMemoryHistoryCommand: async () => ({ versions: [] }),
        UpsertBundleCommand: async (_c: unknown, req: { name: string; instructions: string }) => {
            const row = { id: "g-new", name: req.name, instructions: req.instructions, is_global: true, is_system: false };
            h.rows.push(row);
            return row;
        },
        ReorderGlobalBundlesCommand: async () => {
            h.reorderSaw = h.atReorder?.();
            return {};
        },
    },
}));
vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {}, onMuxEvent: () => () => {} }));

const existing = (id: string, name: string): Bundle =>
    ({ id, name, instructions: `rules for ${name}`, is_global: true, is_system: false, created_at: 0, updated_at: 0 }) as Bundle;

describe("the view of a memory just added", () => {
    beforeEach(() => {
        h.rows = [existing("g-a", "Alpha")];
    });
    afterEach(() => cleanup());

    it("opens only over a list that has the new entry", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();
        await model.refresh();
        model.open({ kind: "new" });
        model.draft.setDraft({ name: "Beta", instructions: "beta rules" });

        // The reorder runs right after the view opens: what the view stands on then.
        h.atReorder = () => ({ view: model.viewAtom(), entry: model.openEntryAtom()?.id ?? null });
        expect(await model.save()).toBe(true);

        expect(h.reorderSaw).toEqual({ view: { kind: "entry", id: "g-new" }, entry: "g-new" });
        expect(model.openEntryAtom()?.name).toBe("Beta");
        model.dispose();
    });

    it("never shows the gone line while the new entry opens", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const { GlobalMemoryFullView } = await import("./GlobalMemoryFullView");
        const model = new GlobalBundleViewModel();
        await model.refresh();
        model.open({ kind: "new" });
        model.draft.setDraft({ name: "Beta", instructions: "beta rules" });
        const view = render(() => <GlobalMemoryFullView model={model} />);
        const gone = t("globalMemory.full.gone");

        const log: boolean[] = [];
        const watcher = setInterval(() => log.push(view.container.textContent?.includes(gone) ?? false), 0);
        await model.save();
        await waitFor(() => expect(model.viewAtom()?.kind).toBe("entry"));
        await new Promise((r) => setTimeout(r, 20));
        clearInterval(watcher);

        expect(log.some(Boolean)).toBe(false);
        expect(view.container.textContent).toContain("beta rules");
        model.dispose();
    });

    it("keeps an open draft and its buttons when the entry is removed elsewhere", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const { GlobalMemoryFullView } = await import("./GlobalMemoryFullView");
        const model = new GlobalBundleViewModel();
        h.rows.push(existing("g-draft", "Draft"));
        await model.refresh();
        model.open({ kind: "entry", id: "g-draft" });
        const view = render(() => <GlobalMemoryFullView model={model} />);
        model.startEdit();
        model.draft.setDraft({ name: "Draft", instructions: "half written" });
        h.rows.splice(h.rows.findIndex((r) => (r as { id: string }).id === "g-draft"), 1);
        await model.refresh();

        const labels = () => [...view.container.querySelectorAll("button")].map((b) => b.textContent?.trim());
        expect(view.container.querySelector("textarea")?.value).toBe("half written");
        expect(labels()).toContain(t("globalMemory.full.cancel"));
        model.draft.cancel();
        await waitFor(() => expect(labels()).not.toContain(t("globalMemory.full.cancel")));
        expect(labels()).not.toContain(t("globalMemory.full.edit"));
        model.dispose();
    });

    it("mounts an entry whose list lands late, and says gone for one the list never gets", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const { GlobalMemoryFullView } = await import("./GlobalMemoryFullView");
        const model = new GlobalBundleViewModel();
        await model.refresh();
        model.open({ kind: "entry", id: "g-late" });
        const view = render(() => <GlobalMemoryFullView model={model} />);
        const gone = t("globalMemory.full.gone");
        expect(view.container.textContent).toContain(gone);

        h.rows.push(existing("g-late", "Late"));
        await model.refresh();
        await waitFor(() => expect(view.container.textContent).toContain("rules for Late"));
        const actions = () => [...view.container.querySelectorAll(".memory-editor-actions button, .memory-editor-actions [role=switch]")].length;
        expect(actions()).toBeGreaterThan(0);
        expect(view.container.textContent).not.toContain(gone);

        // Removed elsewhere while it is open: it can come back, and the view says where.
        h.rows.splice(h.rows.findIndex((r) => (r as { id: string }).id === "g-late"), 1);
        await model.refresh();
        await waitFor(() => expect(view.container.textContent).toContain(t("globalMemory.full.removedElsewhere")));
        expect(view.container.textContent).not.toContain(gone);
        expect(actions(), "nothing to edit, share or remove there").toBe(0);

        model.open({ kind: "entry", id: "g-never" });
        await waitFor(() => expect(view.container.textContent).toContain(gone));
        model.dispose();
    });
});
