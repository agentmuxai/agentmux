// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** When an agent's close of an Editor pane is refused at the end of its wait, the pane says why it stayed. */
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    heard: undefined as undefined | ((cleared: { outcome: string }) => void),
    scope: "",
}));

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, handler: (cleared: { outcome: string }) => void, scope: string) => {
        h.heard = handler;
        h.scope = scope;
        return () => (h.heard = undefined);
    },
}));

// The pane's real state, so that a save and an edit reach the notice as they do in the app.
import { dispatch, registerEditorPane, resetAllSlots, snapshot } from "@/app/store/editor-pane-state-store";
import { EditorCloseRefused } from "./editor-close-refused";

const notice = () => screen.queryByText(/It stays open/);
let tabId = "";
const edit = () => dispatch("b1", { type: "MarkDirty", tabId });
const save = () => dispatch("b1", { type: "ClearDirty", tabId });

beforeEach(() => {
    registerEditorPane("b1");
    dispatch("b1", { type: "OpenFile", path: "/work/notes.txt" });
    tabId = snapshot("b1")!.activeTabId!;
    edit();
});
afterEach(() => {
    cleanup();
    resetAllSlots();
});

describe("EditorCloseRefused", () => {
    it("says why the pane stayed when its close fails with text unsaved", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        expect(h.scope).toBe("block:b1");
        expect(notice()).toBeNull();
        h.heard!({ outcome: "failed" });
        expect(notice()?.textContent).toContain("unsaved changes in notes.txt");
    });

    it("says nothing for a close that is only starting or was kept", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "proceeding" });
        h.heard!({ outcome: "kept_by_user" });
        expect(notice()).toBeNull();
    });

    it("says nothing of a failure with nothing unsaved, also once something is typed", () => {
        save();
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "failed" });
        expect(notice()).toBeNull();
        edit();
        expect(notice()).toBeNull();
    });

    it("goes when the text is saved, and the next edit does not bring it back", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "failed" });
        save();
        expect(notice()).toBeNull();
        edit();
        expect(notice()).toBeNull();
    });

    it("goes when dismissed, and stays gone as the text changes", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "failed" });
        fireEvent.click(screen.getByRole("button", { name: /dismiss/i }));
        save();
        edit();
        expect(notice()).toBeNull();
    });
});
