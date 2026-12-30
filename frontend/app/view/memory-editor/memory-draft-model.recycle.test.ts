// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An unsaved memory edit holds back the idle reload of the window, which would lose it. */

import { createRoot } from "solid-js";
import { describe, expect, it } from "vitest";
import { recycleBlockers } from "@/app/store/recycle-blockers";
import { MemoryDraftModel } from "./memory-draft-model";

const WHY = "a memory entry has unsaved changes";

function editor() {
    return createRoot((dispose) => ({
        dispose,
        model: new MemoryDraftModel<string>({ hash: async (v) => v, equals: (a, b) => a === b, save: async () => {} }),
    }));
}

describe("an unsaved memory edit", () => {
    it("blocks the reload while it differs from what is saved, and not after", () => {
        const { model, dispose } = editor();
        model.startEdit("as saved");
        expect(recycleBlockers()).not.toContain(WHY);
        model.setDraft("typed");
        expect(recycleBlockers()).toContain(WHY);
        model.cancel();
        expect(recycleBlockers()).not.toContain(WHY);
        dispose();
    });

    it("stops blocking once its pane is gone", () => {
        const { model, dispose } = editor();
        model.startNew("a new entry");
        expect(recycleBlockers()).toContain(WHY);
        dispose();
        expect(recycleBlockers()).not.toContain(WHY);
    });
});

describe("what a pane that goes would lose", () => {
    it("is typed text: not an untouched new entry, though Esc still asks there", () => {
        const { model, dispose } = editor();
        model.startNew("");
        expect(model.dirtyAtom()).toBe(true);
        expect(model.holdsTextAtom()).toBe(false);
        model.setDraft("typed");
        expect(model.holdsTextAtom()).toBe(true);
        model.setDraft("");
        expect(model.holdsTextAtom()).toBe(false);
        model.startEdit("as saved");
        expect(model.holdsTextAtom()).toBe(false);
        model.setDraft("typed");
        expect(model.holdsTextAtom()).toBe(true);
        dispose();
    });
});
