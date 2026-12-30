// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Typed text that is not an Editor file is asked about in its pane before the pane goes. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MemoryContent } from "@/app/view/memory-editor/MemoryContent";
import { confirmClosingUnsaved, unsavedBlocks, unsavedHeldCount } from "./editor-unsaved";
import { holdUnsaved, UnsavedHolderPanel } from "./unsaved-holders";

afterEach(() => cleanup());

function pane() {
    const [task, setTask] = createSignal("");
    const [shown, setShown] = createSignal(true);
    const [edited, setEdited] = createSignal(false);
    render(() => (
        <div data-blockid="pane-h">
            <UnsavedHolderPanel blockId="pane-h" />
            <Show when={shown()}>
                <div ref={holdUnsaved(() => (task() ? "the new task" : null))} />
                <MemoryContent content="" editing={true} unsaved={edited()} draft="x" />
            </Show>
        </div>
    ));
    return { setTask, setShown, setEdited };
}

const reveal = vi.fn(async () => {});

describe("a pane holding typed text", () => {
    it("is unsaved only while there is some", () => {
        const p = pane();
        expect(unsavedBlocks()).toEqual([]);
        p.setTask("half");
        expect(unsavedBlocks()).toEqual(["pane-h"]);
        p.setEdited(true);
        expect(unsavedHeldCount()).toBe(2);
        p.setTask("");
        p.setEdited(false);
        expect(unsavedBlocks()).toEqual([]);
    });

    it("asks in the pane, and stays on Keep editing", async () => {
        const p = pane();
        p.setTask("half");
        p.setEdited(true);
        const answer = confirmClosingUnsaved(["pane-h"], reveal);
        await vi.waitFor(() => screen.getByRole("alert"));
        expect(screen.getByRole("alert").textContent).toContain("Unsaved changes in the new task, this memory entry are lost if you go on.");
        fireEvent.click(screen.getByText("Keep editing"));
        expect(await answer).toBe(false);
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("goes on after Discard and continue", async () => {
        const p = pane();
        p.setTask("half");
        const answer = confirmClosingUnsaved(["pane-h"], reveal);
        await vi.waitFor(() => screen.getByRole("alert"));
        fireEvent.click(screen.getByText("Discard and continue"));
        expect(await answer).toBe(true);
    });

    it("asks nothing once what held the text is gone", () => {
        const p = pane();
        p.setTask("half");
        p.setShown(false);
        expect(unsavedBlocks()).toEqual([]);
        expect(unsavedHeldCount()).toBe(0);
    });
});
