// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** When an agent's close of an Editor pane is refused at the end of its wait, the pane says why it stayed. */
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    heard: undefined as undefined | ((cleared: { outcome: string }) => void),
    scope: "",
    names: [] as string[],
}));

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, handler: (cleared: { outcome: string }) => void, scope: string) => {
        h.heard = handler;
        h.scope = scope;
        return () => (h.heard = undefined);
    },
}));
vi.mock("./editor-unsaved", () => ({ unsavedNames: () => h.names }));

import { EditorCloseRefused } from "./editor-close-refused";

const notice = () => screen.queryByText(/It stays open/);

beforeEach(() => {
    h.names = ["notes.txt"];
});
afterEach(cleanup);

describe("EditorCloseRefused", () => {
    it("says why the pane stayed when its close fails with text unsaved", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        expect(h.scope).toBe("block:b1");
        expect(notice()).toBeNull();
        h.heard!({ outcome: "failed" });
        expect(notice()?.textContent).toContain("notes.txt");
    });

    it("says nothing for a close that is only starting or was kept", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "proceeding" });
        h.heard!({ outcome: "kept_by_user" });
        expect(notice()).toBeNull();
    });

    it("says nothing when the text is saved, so something else failed", () => {
        h.names = [];
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "failed" });
        expect(notice()).toBeNull();
    });

    it("goes when dismissed", () => {
        render(() => <EditorCloseRefused blockId="b1" />);
        h.heard!({ outcome: "failed" });
        fireEvent.click(screen.getByRole("button", { name: /dismiss/i }));
        expect(notice()).toBeNull();
    });
});
