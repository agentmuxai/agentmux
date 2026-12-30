// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A task typed but not added is unsaved text of its pane: a close or a move away asks before it goes. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { KanbanNewTask } from "./kanban-new-task";

afterEach(() => cleanup());

const form = () =>
    render(() => (
        <div data-blockid="pane-k">
            <KanbanNewTask model={{} as never} agents={[]} onDone={() => {}} />
        </div>
    ));

describe("a new task half typed", () => {
    it("is unsaved text of its pane, until it is cleared", async () => {
        form();
        const title = screen.getAllByRole("textbox")[0] as HTMLInputElement;
        await Promise.resolve();
        expect(unsavedBlocks()).toEqual([]);
        fireEvent.input(title, { target: { value: "Write the release notes" } });
        expect(unsavedBlocks()).toEqual(["pane-k"]);
        fireEvent.input(title, { target: { value: "" } });
        expect(unsavedBlocks()).toEqual([]);
    });
});
