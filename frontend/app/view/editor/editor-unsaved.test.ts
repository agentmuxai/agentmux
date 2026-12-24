// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A close that would lose an Editor's unsaved text asks that Editor first, and goes ahead only on "discard". */

import { afterEach, describe, expect, it, vi } from "vitest";
import { confirmClosingUnsaved, registerUnsavedEditor, unsavedBlocks, UnsavedQuestion } from "./editor-unsaved";

const stops: (() => void)[] = [];
afterEach(() => {
    stops.splice(0).forEach((stop) => stop());
});

function editor(blockId: string, names: string[]) {
    const held = { names, question: new UnsavedQuestion() };
    stops.push(registerUnsavedEditor(blockId, { names: () => held.names, question: held.question }));
    return held;
}

describe("unsavedBlocks", () => {
    it("names the blocks with unsaved text, of those asked about or of all of them", () => {
        editor("a", ["one.ts"]);
        editor("b", []);
        editor("c", ["two.ts"]);
        expect(unsavedBlocks(["a", "b", "nobody"])).toEqual(["a"]);
        expect(unsavedBlocks()).toEqual(["a", "c"]);
    });
});

describe("confirmClosingUnsaved", () => {
    it("goes ahead at once, showing nothing, when no block has unsaved text", async () => {
        const held = editor("a", []);
        const reveal = vi.fn(async () => {});
        await expect(confirmClosingUnsaved(["a"], reveal)).resolves.toBe(true);
        expect(reveal).not.toHaveBeenCalled();
        expect(held.question.names()).toBeNull();
    });

    it("shows the Editor and waits for the answer", async () => {
        const held = editor("a", ["one.ts"]);
        const reveal = vi.fn(async () => {});
        const closing = confirmClosingUnsaved(["a"], reveal);
        await vi.waitFor(() => expect(held.question.names()).toEqual(["one.ts"]));
        expect(reveal).toHaveBeenCalledWith("a");
        held.question.answer(true);
        await expect(closing).resolves.toBe(true);
        expect(held.question.names()).toBeNull();
    });

    it("asks each Editor in turn and stops at the first one kept", async () => {
        const first = editor("a", ["one.ts"]);
        const second = editor("b", ["two.ts"]);
        const closing = confirmClosingUnsaved(["a", "b"], async () => {});
        await vi.waitFor(() => expect(first.question.names()).not.toBeNull());
        expect(second.question.names()).toBeNull();
        first.question.answer(false);
        await expect(closing).resolves.toBe(false);
        expect(second.question.names()).toBeNull();
    });

    it("a second close while the question is up waits for the same answer", async () => {
        const held = editor("a", ["one.ts"]);
        const closing = confirmClosingUnsaved(["a"], async () => {});
        await vi.waitFor(() => expect(held.question.names()).not.toBeNull());
        const again = confirmClosingUnsaved(["a"], async () => {});
        await Promise.resolve();
        held.question.answer(true);
        await expect(Promise.all([closing, again])).resolves.toEqual([true, true]);
    });

    it("an Editor that goes away while asked keeps the close from happening", async () => {
        const held = { names: ["one.ts"], question: new UnsavedQuestion() };
        const stop = registerUnsavedEditor("a", { names: () => held.names, question: held.question });
        const closing = confirmClosingUnsaved(["a"], async () => {});
        await vi.waitFor(() => expect(held.question.names()).not.toBeNull());
        stop();
        await expect(closing).resolves.toBe(false);
    });
});
