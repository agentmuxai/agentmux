// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

vi.mock("@/util/clipboard", () => ({ readText: async () => "one\ntwo", writeText: async () => {} }));

import { TermViewModel } from "./termViewModel";
import { TermWrap } from "./termwrap";

/** A terminal pane with multi-input on: what the focused shell got, and what was passed to the others. */
function multiInputPane() {
    const focused: string[] = [];
    const others: string[] = [];
    const wrap = Object.assign(Object.create(TermWrap.prototype) as TermWrap, {
        loaded: true,
        pasteActive: false,
        predict: null,
        sendDataHandler: (data: string) => focused.push(data),
        multiInputCallback: (data: string) => others.push(data),
    });
    // As xterm does: a paste turns line breaks into \r, adds the bracketed paste marks, and hands it on at once.
    Object.assign(wrap, {
        terminal: {
            cols: 80,
            buffer: { active: { cursorX: 0 } },
            paste: (text: string) => wrap.handleTermData(`\x1b[200~${text.replace(/\n/g, "\r")}\x1b[201~`),
        },
    });
    const model = Object.assign(Object.create(TermViewModel.prototype) as TermViewModel, { termRef: { current: wrap } });
    return { wrap, model, focused, others };
}

const bytes = "\x1b[200~one\rtwo\x1b[201~";

describe("a paste with multi-input on", () => {
    it("by the paste key or an agent reaches the other terminals as the focused one got it", async () => {
        const { model, focused, others } = multiInputPane();
        model.runTermCommand("term:paste");
        await vi.waitFor(() => expect(focused).toEqual([bytes]));
        expect(others).toEqual([bytes]);
    });

    it("from the menu does too", () => {
        const { model, focused, others } = multiInputPane();
        model.paste("one\ntwo");
        expect(focused).toEqual([bytes]);
        expect(others).toEqual([bytes]);
    });

    it("leaves nothing marked when the terminal hands nothing on", () => {
        const { wrap, focused, others } = multiInputPane();
        Object.assign(wrap.terminal, { paste: () => {} });
        wrap.paste("");
        wrap.handleTermData("\x1b[I");
        expect(focused).toEqual(["\x1b[I"]);
        expect(others).toEqual([]);
    });
});
