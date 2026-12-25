// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A floating pane's side of a close of the last window: its record asks, its own Editors put the question, and the
// answer goes back on the record.

import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { registerUnsavedEditor, UnsavedQuestion } from "@/app/view/editor/editor-unsaved";

const h = vi.hoisted(() => ({
    record: null as unknown as () => { meta: Record<string, unknown> } | null,
    answers: [] as { ask: number; answer: string }[],
}));

vi.mock("@/app/store/services", () => ({
    ObjectService: {
        UpdateObjectMeta: async (_oref: string, meta: Record<string, any>) => {
            h.answers.push(meta["window:closeanswer"]);
        },
    },
}));
vi.mock("@/app/store/mos", () => ({ makeORef: (type: string, id: string) => `${type}:${id}` }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ revealForQuestion: async () => {} }));
vi.mock("@/store/global", () => ({
    atoms: { muxWindow: () => h.record() },
    getApi: () => ({}),
    openFloatingPaneEntriesAtom: () => [],
    pushNotification: () => {},
}));

import { answerCloseAsks } from "./floating-unsaved";

let ask: (at: number) => void;
let stop: () => void;
let unregister: (() => void) | undefined;

beforeEach(() => {
    h.answers = [];
    const [record, setRecord] = createSignal<{ meta: Record<string, unknown> }>({ meta: {} });
    h.record = record;
    ask = (at) => void setRecord({ meta: { "window:closeask": at } });
});

afterEach(() => {
    unregister?.();
    stop();
});

function editor(): UnsavedQuestion {
    const question = new UnsavedQuestion();
    unregister = registerUnsavedEditor("ed-1", { names: () => ["notes.md"], question });
    return question;
}

describe("a floating pane asked about its unsaved text", () => {
    it.each([
        [true, "go"],
        [false, "stay"],
    ])("says it heard, puts its Editor's question, and answers (discard %s: %s)", async (discard, said) => {
        const question = editor();
        stop = answerCloseAsks("f1");
        const at = Date.now() + 1;
        ask(at);
        await vi.waitFor(() => expect(question.names()).toEqual(["notes.md"]));
        expect(h.answers).toEqual([{ ask: at, answer: "asking" }]);
        question.answer(discard);
        await vi.waitFor(() => expect(h.answers.at(-1)).toEqual({ ask: at, answer: said }));
    });

    it("lets an ask from before the page was up pass", async () => {
        const question = editor();
        ask(1);
        stop = answerCloseAsks("f1");
        await new Promise((r) => setTimeout(r, 20));
        expect(question.names()).toBeNull();
        expect(h.answers).toEqual([]);
    });
});
