// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The question before a close: Save, Discard or Keep editing, and it goes once nothing it names is unsaved.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { EditorViewModel } from "./editor-model";
import { UnsavedQuestion } from "./editor-unsaved";
import { EditorUnsavedPanel } from "./editor-unsaved-panel";

afterEach(cleanup);

function asked(save: () => Promise<string | null> = async () => null, names = ["one.ts"]) {
    const [tabs, setTabs] = createSignal(names.map((displayName) => ({ displayName, filePath: `/w/${displayName}`, dirty: true })));
    const question = new UnsavedQuestion();
    const model = { unsavedQuestion: question, tabsAtom: tabs, saveUnsaved: vi.fn(save) } as unknown as EditorViewModel;
    const view = render(() => <EditorUnsavedPanel model={model} />);
    const answer = vi.fn();
    void question.ask(names).then(answer);
    const saved = (...done: string[]) => setTabs((all) => all.map((t) => (done.includes(t.displayName) ? { ...t, dirty: false } : t)));
    const press = (label: string) => fireEvent.click(view.getByRole("button", { name: label }));
    const text = () => view.queryByRole("alert")?.textContent ?? "";
    return { view, question, model, answer, saved, press, text };
}
const settle = () => new Promise((r) => setTimeout(r, 0));

describe("EditorUnsavedPanel", () => {
    it("offers Save, Discard and Keep editing", () => {
        const { view } = asked();
        expect(view.getAllByRole("button").map((b) => b.textContent)).toEqual(["Save and continue", "Discard and continue", "Keep editing"]);
    });

    it("lets the close go on once everything is saved", async () => {
        let done!: () => void;
        const { press, answer, saved, text } = asked(() => new Promise((resolve) => (done = () => resolve(null))));
        press("Save and continue");
        // The last file is marked saved before the save resolves: the question must not take that for a keyboard save.
        saved("one.ts");
        await settle();
        expect(answer).not.toHaveBeenCalled();
        done();
        await settle();
        expect(answer).toHaveBeenCalledWith(true);
        expect(text()).toBe("");
    });

    it("stays and says why when a save fails", async () => {
        const { press, answer, text } = asked(async () => "one.ts wasn't saved. permission denied");
        press("Save and continue");
        await settle();
        expect(answer).not.toHaveBeenCalled();
        expect(text()).toContain("permission denied");
    });

    it("goes, keeping everything open, when the files are saved some other way", async () => {
        const { saved, answer, text } = asked(undefined, ["one.ts", "two.ts"]);
        saved("one.ts");
        await settle();
        expect(answer).not.toHaveBeenCalled();
        expect(text()).toContain("two.ts");
        expect(text()).not.toContain("one.ts");
        saved("two.ts");
        await settle();
        expect(answer).toHaveBeenCalledWith(false);
        expect(text()).toBe("");
    });

    it("an answer given while saving stands", async () => {
        let done!: () => void;
        const { press, answer } = asked(() => new Promise((resolve) => (done = () => resolve(null))));
        press("Save and continue");
        press("Keep editing");
        done();
        await settle();
        expect(answer.mock.calls).toEqual([[false]]);
    });
});
