// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PermissionRequestEvent } from "../../../agent-model/types";
import type { DecisionActions } from "./decision-panel-actions";
import { useDecisionKeys } from "./decision-panel-keys";
import type { DecisionOutcome } from "./decision-panel-model";
import type { DecisionState } from "./decision-panel-state";

function makePermissionRequest(id = "req-1"): PermissionRequestEvent {
    return {
        type: "permission_request",
        request_id: id,
        tool: "bash",
        target: "ls",
        risk: "medium",
    };
}

interface TestHarness {
    panelEl: HTMLElement;
    feedbackTextarea: HTMLTextAreaElement;
    composerEl: HTMLTextAreaElement;
    outsideBtn: HTMLButtonElement;
    state: DecisionState;
    actions: DecisionActions;
    setRequest: (r: PermissionRequestEvent | null) => void;
    setDenyModeVal: (v: boolean) => void;
    setScopeVal: (s: DecisionOutcome["scope"]) => void;
    onDefer: ReturnType<typeof vi.fn>;
    onDecide: ReturnType<typeof vi.fn>;
    dispose: () => void;
}

function setupDecisionKeys(initialRequest: PermissionRequestEvent | null = makePermissionRequest(), withOnDefer = true): TestHarness {
    const panelEl = document.createElement("div");
    panelEl.tabIndex = -1;
    const feedbackTextarea = document.createElement("textarea");
    panelEl.appendChild(feedbackTextarea);
    document.body.appendChild(panelEl);

    const composerEl = document.createElement("textarea");
    document.body.appendChild(composerEl);

    const outsideBtn = document.createElement("button");
    document.body.appendChild(outsideBtn);

    let setRequest!: (r: PermissionRequestEvent | null) => void;
    let setDenyModeVal!: (v: boolean) => void;
    let setScopeVal!: (s: DecisionOutcome["scope"]) => void;
    const onDefer = vi.fn();
    const onDecide = vi.fn();

    let state!: DecisionState;
    let actions!: DecisionActions;

    const dispose = createRoot((d) => {
        const [request, setReq] = createSignal<PermissionRequestEvent | null>(initialRequest);
        const [denyMode, setDeny] = createSignal(false);
        const [scope, setSc] = createSignal<DecisionOutcome["scope"]>("once");
        const [minimized, setMin] = createSignal(false);

        setRequest = setReq;
        setDenyModeVal = setDeny;
        setScopeVal = setSc;

        state = {
            request,
            rootEl: panelEl,
            denyMode,
            setDenyMode: vi.fn((v: boolean) => setDeny(v)),
            scope,
            setScope: vi.fn((s: DecisionOutcome["scope"]) => setSc(s)),
            minimized,
            setMinimized: vi.fn((v: boolean) => setMin(v)),
            props: {
                pending: () => [],
                onDecide,
                onDefer: withOnDefer ? onDefer : undefined,
            },
        } as unknown as DecisionState;

        actions = {
            dispatchAllow: vi.fn(),
            dispatchDeny: vi.fn(),
        } as unknown as DecisionActions;

        useDecisionKeys(state, actions);
        return d;
    });

    return {
        panelEl,
        feedbackTextarea,
        composerEl,
        outsideBtn,
        state,
        actions,
        setRequest,
        setDenyModeVal,
        setScopeVal,
        onDefer,
        onDecide,
        dispose,
    };
}

function expectCounts(
    h: TestHarness,
    expected: {
        allow?: number;
        deny?: number;
        denyMode?: number;
        minimized?: number;
        scope?: number;
        defer?: number;
    },
) {
    expect(h.actions.dispatchAllow).toHaveBeenCalledTimes(expected.allow ?? 0);
    expect(h.actions.dispatchDeny).toHaveBeenCalledTimes(expected.deny ?? 0);
    expect(h.state.setDenyMode).toHaveBeenCalledTimes(expected.denyMode ?? 0);
    expect(h.state.setMinimized).toHaveBeenCalledTimes(expected.minimized ?? 0);
    expect(h.state.setScope).toHaveBeenCalledTimes(expected.scope ?? 0);
    expect(h.onDefer).toHaveBeenCalledTimes(expected.defer ?? 0);
}

function fireKey(
    target: EventTarget,
    key: string,
    options: { shiftKey?: boolean; isComposing?: boolean; keyCode?: number } = {},
) {
    const event = new KeyboardEvent("keydown", {
        key,
        shiftKey: options.shiftKey ?? false,
        bubbles: true,
        cancelable: true,
    });
    if (options.isComposing !== undefined) {
        Object.defineProperty(event, "isComposing", { value: options.isComposing, configurable: true });
    }
    if (options.keyCode !== undefined) {
        Object.defineProperty(event, "keyCode", { value: options.keyCode, configurable: true });
    }

    const prevDefault = vi.spyOn(event, "preventDefault");
    const stopProp = vi.spyOn(event, "stopPropagation");

    target.dispatchEvent(event);
    return { event, prevDefault, stopProp };
}

describe("useDecisionKeys", () => {
    let h: TestHarness;

    beforeEach(() => {
        document.body.innerHTML = "";
    });

    afterEach(() => {
        h?.dispose();
        document.body.innerHTML = "";
    });

    describe("Enter, Shift+Enter, and deny mode", () => {
        it("Enter allows, Shift+Enter opens deny, Enter in deny mode denies", () => {
            h = setupDecisionKeys();

            // Plain Enter in panel allows
            const e1 = fireKey(h.panelEl, "Enter");
            expect(e1.prevDefault).toHaveBeenCalledTimes(1);
            expect(e1.stopProp).not.toHaveBeenCalled();
            expect(h.actions.dispatchAllow).toHaveBeenCalledWith(e1.event);
            expectCounts(h, { allow: 1, deny: 0, denyMode: 0, minimized: 0, scope: 0, defer: 0 });

            // Shift+Enter in panel opens deny mode
            const e2 = fireKey(h.panelEl, "Enter", { shiftKey: true });
            expect(e2.prevDefault).toHaveBeenCalledTimes(1);
            expect(e2.stopProp).not.toHaveBeenCalled();
            expect(h.state.setDenyMode).toHaveBeenCalledWith(true);
            expectCounts(h, { allow: 1, deny: 0, denyMode: 1, minimized: 0, scope: 0, defer: 0 });

            // Now in deny mode, Enter denies
            h.setDenyModeVal(true);
            const e3 = fireKey(h.panelEl, "Enter");
            expect(e3.prevDefault).toHaveBeenCalledTimes(1);
            expect(e3.stopProp).not.toHaveBeenCalled();
            expectCounts(h, { allow: 1, deny: 1, denyMode: 1, minimized: 0, scope: 0, defer: 0 });

            // Outside panel on a non-editable element (!editable && !inPanel) Enter still allows
            h.setDenyModeVal(false);
            const e4 = fireKey(h.outsideBtn, "Enter");
            expect(e4.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { allow: 2, deny: 1, denyMode: 1, minimized: 0, scope: 0, defer: 0 });

            // Outside panel on a non-editable element Shift+Enter opens deny mode
            const e5 = fireKey(h.outsideBtn, "Enter", { shiftKey: true });
            expect(e5.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { allow: 2, deny: 1, denyMode: 2, minimized: 0, scope: 0, defer: 0 });
        });

        it("Shift+Enter in deny mode outside the reason box denies", () => {
            h = setupDecisionKeys();
            h.setDenyModeVal(true);

            // Shift+Enter on panelEl in deny mode denies
            const e1 = fireKey(h.panelEl, "Enter", { shiftKey: true });
            expect(e1.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { allow: 0, deny: 1, denyMode: 0, minimized: 0, scope: 0, defer: 0 });

            // Shift+Enter on outsideBtn in deny mode denies
            const e2 = fireKey(h.outsideBtn, "Enter", { shiftKey: true });
            expect(e2.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { allow: 0, deny: 2, denyMode: 0, minimized: 0, scope: 0, defer: 0 });
        });

        it("in the reason box Enter does nothing here and Shift+Enter denies (with and without deny mode)", () => {
            h = setupDecisionKeys();

            // Enter inside feedback textarea does nothing (inserts newline)
            const e1 = fireKey(h.feedbackTextarea, "Enter");
            expect(e1.prevDefault).not.toHaveBeenCalled();
            expect(e1.stopProp).not.toHaveBeenCalled();
            expectCounts(h, { allow: 0, deny: 0, denyMode: 0, minimized: 0, scope: 0, defer: 0 });

            // Shift+Enter inside feedback textarea denies
            const e2 = fireKey(h.feedbackTextarea, "Enter", { shiftKey: true });
            expect(e2.prevDefault).toHaveBeenCalledTimes(1);
            expect(e2.stopProp).not.toHaveBeenCalled();
            expectCounts(h, { allow: 0, deny: 1, denyMode: 0, minimized: 0, scope: 0, defer: 0 });

            // Now with deny mode on (the only time reason box is on screen):
            // Plain Enter still does nothing
            h.setDenyModeVal(true);
            const e3 = fireKey(h.feedbackTextarea, "Enter");
            expect(e3.prevDefault).not.toHaveBeenCalled();
            expect(e3.stopProp).not.toHaveBeenCalled();
            expectCounts(h, { allow: 0, deny: 1, denyMode: 0, minimized: 0, scope: 0, defer: 0 });

            // Shift+Enter still denies
            const e4 = fireKey(h.feedbackTextarea, "Enter", { shiftKey: true });
            expect(e4.prevDefault).toHaveBeenCalledTimes(1);
            expect(e4.stopProp).not.toHaveBeenCalled();
            expectCounts(h, { allow: 0, deny: 2, denyMode: 0, minimized: 0, scope: 0, defer: 0 });
        });
    });

    describe("caret in external message box (editable outside panel)", () => {
        it("none of Enter, Escape, O, S, P, G does anything, and the key is not stopped", () => {
            h = setupDecisionKeys();
            h.setDenyModeVal(true); // even in deny mode

            const keysToTest = [
                { key: "Enter", opts: {} },
                { key: "Enter", opts: { shiftKey: true } },
                { key: "Escape", opts: {} },
                { key: "o", opts: {} },
                { key: "O", opts: {} },
                { key: "s", opts: {} },
                { key: "S", opts: {} },
                { key: "p", opts: {} },
                { key: "P", opts: {} },
                { key: "g", opts: {} },
                { key: "G", opts: {} },
            ];

            for (const { key, opts } of keysToTest) {
                const res = fireKey(h.composerEl, key, opts);
                expect(res.prevDefault).not.toHaveBeenCalled();
                expect(res.stopProp).not.toHaveBeenCalled();
                expectCounts(h, { allow: 0, deny: 0, denyMode: 0, minimized: 0, scope: 0, defer: 0 });
            }
        });
    });

    describe("Escape minimizes and defers", () => {
        it("Escape minimizes and calls onDefer, once; stopped with preventDefault and stopPropagation; does not allow or deny or leave deny mode", () => {
            h = setupDecisionKeys();
            h.setDenyModeVal(true);

            const res = fireKey(h.panelEl, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expect(res.stopProp).toHaveBeenCalledTimes(1);
            expect(h.state.setMinimized).toHaveBeenCalledWith(true);
            // Must minimize and defer, and NOT allow, NOT deny, NOT leave deny mode (setDenyMode not called)
            expectCounts(h, { minimized: 1, defer: 1, allow: 0, deny: 0, denyMode: 0, scope: 0 });
        });

        it("Escape from outside the panel on a non-field element (outsideBtn) minimizes and defers", () => {
            h = setupDecisionKeys();

            const res = fireKey(h.outsideBtn, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expect(res.stopProp).toHaveBeenCalledTimes(1);
            expect(h.state.setMinimized).toHaveBeenCalledWith(true);
            expectCounts(h, { minimized: 1, defer: 1, allow: 0, deny: 0, denyMode: 0, scope: 0 });
        });

        it("Escape from inside feedback textarea also minimizes and calls onDefer", () => {
            h = setupDecisionKeys();

            const res = fireKey(h.feedbackTextarea, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expect(res.stopProp).toHaveBeenCalledTimes(1);
            expect(h.state.setMinimized).toHaveBeenCalledWith(true);
            expectCounts(h, { minimized: 1, defer: 1, allow: 0, deny: 0, denyMode: 0, scope: 0 });
        });

        it("a missing onDefer breaks nothing on Escape", () => {
            h = setupDecisionKeys(makePermissionRequest(), false);

            expect(() => {
                const res = fireKey(h.panelEl, "Escape");
                expect(res.prevDefault).toHaveBeenCalledTimes(1);
                expect(res.stopProp).toHaveBeenCalledTimes(1);
                expectCounts(h, { minimized: 1, defer: 0, allow: 0, deny: 0, denyMode: 0, scope: 0 });
            }).not.toThrow();
        });
    });

    describe("scope keys O, S, P, G", () => {
        it("O, S, P, G in both cases set their own scope and nothing else (outside and inside panelEl)", () => {
            h = setupDecisionKeys();

            const cases: Array<[string, DecisionOutcome["scope"]]> = [
                ["o", "once"],
                ["O", "once"],
                ["s", "session"],
                ["S", "session"],
                ["p", "project"],
                ["P", "project"],
                ["g", "global"],
                ["G", "global"],
            ];

            let scopeCount = 0;
            // Test from outsideBtn
            for (const [key, expectedScope] of cases) {
                const res = fireKey(h.outsideBtn, key);
                scopeCount++;
                expect(h.state.setScope).toHaveBeenCalledWith(expectedScope);
                expect(res.prevDefault).toHaveBeenCalledTimes(1);
                expect(res.stopProp).not.toHaveBeenCalled();
                // Check every count: setting scope does not allow, deny, open deny mode, or minimize
                expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });
            }

            // O, S, P, G with focus inside the panel, not in reason box (panelEl), set the scope
            for (const [key, expectedScope] of cases) {
                const res = fireKey(h.panelEl, key);
                scopeCount++;
                expect(h.state.setScope).toHaveBeenCalledWith(expectedScope);
                expect(res.prevDefault).toHaveBeenCalledTimes(1);
                expect(res.stopProp).not.toHaveBeenCalled();
                expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });
            }

            // Other single letters do nothing and NEVER allow
            for (const invalid of ["a", "A", "z", "Z", "x", "1", " "]) {
                const res = fireKey(h.outsideBtn, invalid);
                expect(res.prevDefault).not.toHaveBeenCalled();
                expect(res.stopProp).not.toHaveBeenCalled();
                expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });

                const resPanel = fireKey(h.panelEl, invalid);
                expect(resPanel.prevDefault).not.toHaveBeenCalled();
                expect(resPanel.stopProp).not.toHaveBeenCalled();
                expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });
            }

            // Names longer than one character do nothing
            for (const longKey of ["ArrowUp", "Tab", "F1", "Shift", "Backspace", "toString", "constructor"]) {
                const res = fireKey(h.outsideBtn, longKey);
                expect(res.prevDefault).not.toHaveBeenCalled();
                expect(res.stopProp).not.toHaveBeenCalled();
                expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });
            }

            // Typing scope keys inside an editable element (composer or feedback) does not change scope
            const resFeedback = fireKey(h.feedbackTextarea, "o");
            expect(resFeedback.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });

            const resComposer = fireKey(h.composerEl, "s");
            expect(resComposer.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { scope: scopeCount, allow: 0, deny: 0, denyMode: 0, minimized: 0, defer: 0 });
        });
    });

    describe("composing / IME keys", () => {
        it("a key pressed while an input method is composing does nothing (isComposing or keyCode 229)", () => {
            h = setupDecisionKeys();

            const composingVariants = [
                { isComposing: true, keyCode: 0 },
                { isComposing: false, keyCode: 229 },
                { isComposing: true, keyCode: 229 },
            ];

            const keys = ["Enter", "Escape", "o", "O", "s", "p", "g"];

            for (const variant of composingVariants) {
                for (const key of keys) {
                    const res = fireKey(h.panelEl, key, variant);
                    expect(res.prevDefault).not.toHaveBeenCalled();
                    expect(res.stopProp).not.toHaveBeenCalled();
                    expectCounts(h, { allow: 0, deny: 0, denyMode: 0, minimized: 0, scope: 0, defer: 0 });
                }
            }
        });
    });

    describe("key stopping behavior", () => {
        it("when key is used it is stopped (preventDefault, and stopPropagation for Escape), and otherwise not", () => {
            h = setupDecisionKeys();

            // Used: Allow
            const eAllow = fireKey(h.panelEl, "Enter");
            expect(eAllow.prevDefault).toHaveBeenCalledTimes(1);
            expect(eAllow.stopProp).not.toHaveBeenCalled();

            // Used: Deny mode
            const eDenyMode = fireKey(h.panelEl, "Enter", { shiftKey: true });
            expect(eDenyMode.prevDefault).toHaveBeenCalledTimes(1);
            expect(eDenyMode.stopProp).not.toHaveBeenCalled();

            // Used: Scope key
            const eScope = fireKey(h.outsideBtn, "p");
            expect(eScope.prevDefault).toHaveBeenCalledTimes(1);
            expect(eScope.stopProp).not.toHaveBeenCalled();

            // Used: Escape (both preventDefault and stopPropagation)
            const eEsc = fireKey(h.panelEl, "Escape");
            expect(eEsc.prevDefault).toHaveBeenCalledTimes(1);
            expect(eEsc.stopProp).toHaveBeenCalledTimes(1);

            // Unused: letter 'm'
            const eUnused = fireKey(h.outsideBtn, "m");
            expect(eUnused.prevDefault).not.toHaveBeenCalled();
            expect(eUnused.stopProp).not.toHaveBeenCalled();
        });
    });

    describe("no request open", () => {
        it("with no request open, no key does anything", () => {
            h = setupDecisionKeys(null);

            for (const key of ["Enter", "Escape", "o", "s", "p", "g"]) {
                const res = fireKey(h.panelEl, key);
                expect(res.prevDefault).not.toHaveBeenCalled();
                expect(res.stopProp).not.toHaveBeenCalled();
                expectCounts(h, { allow: 0, deny: 0, denyMode: 0, minimized: 0, scope: 0, defer: 0 });
            }
        });
    });
});
