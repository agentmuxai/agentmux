// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { tipWhenCut } from "./kanban-cut-tip";

// Stubbed before the helper makes its one observer.
const resize = vi.hoisted(() => {
    const fire: ((el: Element) => void)[] = [];
    vi.stubGlobal(
        "ResizeObserver",
        class {
            constructor(cb: (entries: { target: Element }[]) => void) {
                fire.push((el) => cb([{ target: el }]));
            }
            observe() {}
            unobserve() {}
        }
    );
    return fire;
});

function title(shown: number, whole: number): HTMLElement {
    const el = document.createElement("span");
    Object.defineProperty(el, "clientHeight", { value: shown });
    Object.defineProperty(el, "scrollHeight", { value: whole, configurable: true });
    document.body.appendChild(el);
    return el;
}

afterEach(() => (document.body.innerHTML = ""));

describe("tipWhenCut", () => {
    it("gives a cut title its full words, follows them, and gives a whole title none", async () => {
        const [words, setWords] = createSignal("A long title");
        const cut = title(54, 90);
        const whole = title(36, 36);
        const dispose = createRoot((d) => {
            tipWhenCut(cut, words);
            tipWhenCut(whole, () => "Short");
            return d;
        });
        resize[0](cut);
        resize[0](whole);
        expect(cut.dataset.hoverTip).toBe("A long title");
        expect(whole.dataset.hoverTip).toBeUndefined();
        setWords("Another long title");
        await Promise.resolve();
        expect(cut.dataset.hoverTip).toBe("Another long title");
        dispose();
    });
});
