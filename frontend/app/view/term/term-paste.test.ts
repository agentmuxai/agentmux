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
    const wrap = Object.assign(Object.create(TermWrap.prototype), {
        loaded: true,
        pasteActive: false,
        predict: null,
        sendDataHandler: (data: string) => focused.push(data),
        multiInputCallback: (data: string) => others.push(data),
    }) as TermWrap;
    // As xterm does: a paste turns line breaks into \r, adds the bracketed paste marks, and hands it on at once.
    Object.assign(wrap, {
        terminal: {
            cols: 80,
            buffer: { active: { cursorX: 0 } },
            modes: { bracketedPasteMode: true },
            paste: (text: string) => wrap.handleTermData(`\x1b[200~${text.replace(/\n/g, "\r")}\x1b[201~`),
        },
    });
    const model = Object.assign(Object.create(TermViewModel.prototype), { termRef: { current: wrap } }) as TermViewModel;
    return { wrap, model, focused, others };
}

const bytes = "\x1b[200~one\rtwo\x1b[201~";

describe("a paste with multi-input on", () => {
    it("by the paste key reaches the other terminals as the focused one got it", async () => {
        const { model, focused, others } = multiInputPane();
        model.runTermCommand("term:paste");
        await vi.waitFor(() => expect(focused).toEqual([bytes]));
        expect(others).toEqual([bytes]);
    });

    it("by an agent reaches the terminal it named and no other", async () => {
        const { model, focused, others } = multiInputPane();
        expect(await model.agentPaste()).toEqual({ ran: true });
        await vi.waitFor(() => expect(focused).toEqual([bytes]));
        expect(others).toEqual([]);
    });

    it("by an agent pressing the paste key is refused, as the key would reach every terminal", async () => {
        const { wrap, model } = multiInputPane();
        expect(await model.pasteKeyRefusal()).toMatch(/multi-input is on/);
        wrap.multiInputCallback = null;
        expect(await model.pasteKeyRefusal()).toBeUndefined();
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
