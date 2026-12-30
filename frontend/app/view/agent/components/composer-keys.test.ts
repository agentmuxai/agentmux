// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    loadOlderAgentHistory: vi.fn(),
    rememberSent: vi.fn(),
    saveAgentDraft: vi.fn(),
}));

vi.mock("../agent-input-history", async (orig) => {
    const real = (await orig()) as Record<string, unknown>;
    return {
        ...real,
        loadOlderAgentHistory: (...a: unknown[]) => hub.loadOlderAgentHistory(...a),
        rememberSent: (...a: unknown[]) => hub.rememberSent(...a),
        saveAgentDraft: (...a: unknown[]) => hub.saveAgentDraft(...a),
    };
});

const feedbackHub = vi.hoisted(() => ({
    noteSuggestionTaken: vi.fn(),
}));

vi.mock("../hooks/next-prompt-feedback", () => ({
    noteSuggestionTaken: (...a: unknown[]) => feedbackHub.noteSuggestionTaken(...a),
}));

import type { AttachmentDraft } from "../attachments/attachment-draft";
import type { SlashCommand } from "../commands/types";
import type { Recalled } from "../hooks/recall-waiting";
import type { ComposerCallbacks, ComposerCtx } from "./composer-context";
import { handleKeyDown } from "./composer-keys";

interface TestHarness {
    ctx: ComposerCtx;
    textarea: HTMLTextAreaElement;
    callbacks: {
        onSendMessage: ReturnType<typeof vi.fn>;
        onTyping: ReturnType<typeof vi.fn>;
        onStopAgent: ReturnType<typeof vi.fn>;
        onRecallLatestQueued: ReturnType<typeof vi.fn>;
    };
    attachmentDraft: {
        count: ReturnType<typeof vi.fn>;
        processingCount: ReturnType<typeof vi.fn>;
        refs: ReturnType<typeof vi.fn>;
        clearAfterSend: ReturnType<typeof vi.fn>;
        restoreRefs: ReturnType<typeof vi.fn>;
        items: ReturnType<typeof vi.fn>;
    };
    focusLastTile: ReturnType<typeof vi.fn>;
    setAutocompletePrefix: (p: string | null) => void;
    setAutocompleteIndex: (i: number | ((prev: number) => number)) => void;
    setCompletions: (list: SlashCommand[]) => void;
    setVisibleSuggestion: (s: string | undefined) => void;
    setIsBangCmd: ReturnType<typeof vi.fn>;
    setHistorySearch: ReturnType<typeof vi.fn>;
    showSendHint: ReturnType<typeof vi.fn>;
    maskCurrentSuggestion: ReturnType<typeof vi.fn>;
    dispose: () => void;
}

function setupComposerKeys(
    options: {
        initialText?: string;
        selectionStart?: number;
        selectionEnd?: number;
        sentHistory?: string[];
        histPos?: number;
        histDraft?: string;
        historyAgent?: string | null;
        draftBlockId?: string | undefined;
        attachmentCount?: number;
        hasAttachmentDraft?: boolean;
        hasAttachmentRefs?: boolean;
        hasProcessingAttachments?: boolean;
        hasFocusLastTile?: boolean;
        completions?: SlashCommand[];
        autocompletePrefix?: string | null;
        autocompleteIndex?: number;
        visibleSuggestion?: string;
        onStopAgentReturn?: boolean | void;
        hasOnStopAgent?: boolean;
        onRecallLatestQueued?: () => Recalled | Promise<Recalled | null> | null;
    } = {},
): TestHarness {
    const textarea = document.createElement("textarea");
    document.body.appendChild(textarea);
    if (options.initialText !== undefined) {
        textarea.value = options.initialText;
    }
    const selStart = options.selectionStart ?? textarea.value.length;
    const selEnd = options.selectionEnd ?? textarea.value.length;
    textarea.setSelectionRange(selStart, selEnd);

    const onSendMessage = vi.fn();
    const onTyping = vi.fn();
    const onStopAgent = vi.fn(() => options.onStopAgentReturn);
    const onRecallLatestQueued = vi.fn(
        options.onRecallLatestQueued ?? (() => null),
    );

    const focusLastTile = vi.fn();
    const setIsBangCmd = vi.fn();
    const setHistorySearch = vi.fn();
    const showSendHint = vi.fn();
    const maskCurrentSuggestion = vi.fn();

    const attachmentDraft = {
        count: vi.fn(() => options.attachmentCount ?? 0),
        processingCount: vi.fn(() => (options.hasProcessingAttachments ? 1 : 0)),
        refs: vi.fn(() => (options.hasAttachmentRefs ? [{ id: "ref-1", name: "file.png" }] : [])),
        clearAfterSend: vi.fn(),
        restoreRefs: vi.fn().mockResolvedValue(undefined),
        items: vi.fn(() => []),
    };

    let setAutocompletePrefix!: (p: string | null) => void;
    let setAutocompleteIndex!: (i: number | ((prev: number) => number)) => void;
    let setCompletions!: (list: SlashCommand[]) => void;
    let setVisibleSuggestion!: (s: string | undefined) => void;
    let ctx!: ComposerCtx;

    const dispose = createRoot((d) => {
        const [autoPrefix, setPrefix] = createSignal<string | null>(options.autocompletePrefix ?? null);
        const [autoIndex, setIndex] = createSignal<number>(options.autocompleteIndex ?? 0);
        const [comps, setComps] = createSignal<SlashCommand[]>(options.completions ?? []);
        const [visSuggestion, setVisSuggestion] = createSignal<string | undefined>(options.visibleSuggestion);

        setAutocompletePrefix = setPrefix;
        setAutocompleteIndex = setIndex;
        setCompletions = setComps;
        setVisibleSuggestion = setVisSuggestion;

        const sentHistory = options.sentHistory ? [...options.sentHistory] : [];
        const hist = {
            pos: options.histPos ?? sentHistory.length,
            draft: options.histDraft ?? "",
        };

        const props: ComposerCallbacks = {
            onSendMessage,
            onTyping,
            onStopAgent: options.hasOnStopAgent !== false ? onStopAgent : undefined,
            onRecallLatestQueued,
        };

        ctx = {
            props,
            textarea: () => textarea,
            draftBlockId: "draftBlockId" in options ? options.draftBlockId : "test-block",
            historyAgent: options.historyAgent !== undefined ? options.historyAgent : "test-agent",
            attachmentDraft: options.hasAttachmentDraft !== false ? (attachmentDraft as unknown as AttachmentDraft) : undefined,
            sentHistory,
            hist,
            escClearedDraft: null,
            undoWhile: "",
            composing: false,
            typingScrollPending: false,
            focusLastTile: options.hasFocusLastTile !== false ? focusLastTile : undefined,
            autocompletePrefix: autoPrefix,
            setAutocompletePrefix: (p) => setPrefix(p),
            autocompleteIndex: autoIndex,
            setAutocompleteIndex: (update) => setIndex(update),
            completions: comps,
            setIsBangCmd,
            setHistorySearch,
            showSendHint,
            visibleSuggestion: visSuggestion,
            maskCurrentSuggestion,
        };

        return d;
    });

    return {
        ctx,
        textarea,
        callbacks: {
            onSendMessage,
            onTyping,
            onStopAgent,
            onRecallLatestQueued,
        },
        attachmentDraft,
        focusLastTile,
        setAutocompletePrefix,
        setAutocompleteIndex,
        setCompletions,
        setVisibleSuggestion,
        setIsBangCmd,
        setHistorySearch,
        showSendHint,
        maskCurrentSuggestion,
        dispose,
    };
}

function pressKey(
    h: TestHarness,
    key: string,
    options: {
        shiftKey?: boolean;
        ctrlKey?: boolean;
        altKey?: boolean;
        metaKey?: boolean;
        isComposing?: boolean;
        keyCode?: number;
    } = {},
) {
    const event = new KeyboardEvent("keydown", {
        key,
        shiftKey: options.shiftKey ?? false,
        ctrlKey: options.ctrlKey ?? false,
        altKey: options.altKey ?? false,
        metaKey: options.metaKey ?? false,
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
    handleKeyDown(h.ctx, event);
    return { event, prevDefault };
}

function setScrollDimensions(ta: HTMLTextAreaElement, scrollHeight: number, clientHeight: number) {
    Object.defineProperty(ta, "scrollHeight", { value: scrollHeight, configurable: true });
    Object.defineProperty(ta, "clientHeight", { value: clientHeight, configurable: true });
}

function expectCounts(
    h: TestHarness,
    expected: {
        sendMessage?: number;
        typing?: number;
        stopAgent?: number;
        recallQueued?: number;
        focusLastTile?: number;
        historySearch?: number;
        loadOlderHistory?: number;
        suggestionTaken?: number;
        maskSuggestion?: number;
    },
) {
    expect(h.callbacks.onSendMessage).toHaveBeenCalledTimes(expected.sendMessage ?? 0);
    expect(h.callbacks.onTyping).toHaveBeenCalledTimes(expected.typing ?? 0);
    expect(h.callbacks.onStopAgent).toHaveBeenCalledTimes(expected.stopAgent ?? 0);
    expect(h.callbacks.onRecallLatestQueued).toHaveBeenCalledTimes(expected.recallQueued ?? 0);
    expect(h.focusLastTile).toHaveBeenCalledTimes(expected.focusLastTile ?? 0);
    expect(h.setHistorySearch).toHaveBeenCalledTimes(expected.historySearch ?? 0);
    expect(hub.loadOlderAgentHistory).toHaveBeenCalledTimes(expected.loadOlderHistory ?? 0);
    expect(feedbackHub.noteSuggestionTaken).toHaveBeenCalledTimes(expected.suggestionTaken ?? 0);
    expect(h.maskCurrentSuggestion).toHaveBeenCalledTimes(expected.maskSuggestion ?? 0);
}

function expectState(
    h: TestHarness,
    expected: {
        value?: string;
        selectionStart?: number;
        selectionEnd?: number;
        histPos?: number;
        histDraft?: string;
        autocompletePrefix?: string | null;
        autocompleteIndex?: number;
        escClearedDraft?: string | null;
        undoWhile?: string;
    },
) {
    if (expected.value !== undefined) {
        expect(h.textarea.value).toBe(expected.value);
    }
    if (expected.selectionStart !== undefined) {
        expect(h.textarea.selectionStart).toBe(expected.selectionStart);
    }
    if (expected.selectionEnd !== undefined) {
        expect(h.textarea.selectionEnd).toBe(expected.selectionEnd);
    }
    if (expected.histPos !== undefined) {
        expect(h.ctx.hist.pos).toBe(expected.histPos);
    }
    if (expected.histDraft !== undefined) {
        expect(h.ctx.hist.draft).toBe(expected.histDraft);
    }
    if (expected.autocompletePrefix !== undefined) {
        expect(h.ctx.autocompletePrefix()).toBe(expected.autocompletePrefix);
    }
    if (expected.autocompleteIndex !== undefined) {
        expect(h.ctx.autocompleteIndex()).toBe(expected.autocompleteIndex);
    }
    if (expected.escClearedDraft !== undefined) {
        expect(h.ctx.escClearedDraft).toBe(expected.escClearedDraft);
    }
    if (expected.undoWhile !== undefined) {
        expect(h.ctx.undoWhile).toBe(expected.undoWhile);
    }
}

describe("composer-keys", () => {
    let h: TestHarness;

    beforeEach(() => {
        hub.loadOlderAgentHistory.mockClear();
        hub.rememberSent.mockClear();
        hub.saveAgentDraft.mockClear();
        feedbackHub.noteSuggestionTaken.mockClear();
    });

    afterEach(() => {
        if (h) {
            h.dispose();
            h.textarea.remove();
        }
    });

    describe("1. Enter, Shift+Enter, and IME composition", () => {
        it("Enter sends once with text, clears box, and stops the key", () => {
            h = setupComposerKeys({ initialText: "hello world" });
            const { prevDefault } = pressKey(h, "Enter");

            expect(prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { sendMessage: 1, typing: 1, maskSuggestion: 1 });
            expect(h.callbacks.onSendMessage).toHaveBeenCalledWith("hello world");
            expectState(h, { value: "", selectionStart: 0, selectionEnd: 0 });
        });

        it("Shift+Enter does not send, does not clear, and is left to the browser", () => {
            h = setupComposerKeys({ initialText: "hello world" });
            const { prevDefault } = pressKey(h, "Enter", { shiftKey: true });

            expect(prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "hello world" });
        });

        it("Enter with empty text does not send, but prevents default (newline)", () => {
            h = setupComposerKeys({ initialText: "" });
            const { prevDefault } = pressKey(h, "Enter");

            expect(prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, {});
            expectState(h, { value: "" });
        });

        it("while IME is composing (isComposing or keyCode 229), Enter, Escape, Arrows, Backspace and Tab do nothing", () => {
            const variants = [
                { isComposing: true, keyCode: 0 },
                { isComposing: false, keyCode: 229 },
                { isComposing: true, keyCode: 229 },
            ];

            for (const variant of variants) {
                h = setupComposerKeys({ initialText: "typing...", attachmentCount: 2 });
                for (const key of ["Enter", "Escape", "ArrowUp", "ArrowDown", "Backspace", "Tab"]) {
                    const { prevDefault } = pressKey(h, key, variant);
                    expect(prevDefault).not.toHaveBeenCalled();
                    expectCounts(h, {});
                    expectState(h, { value: "typing..." });
                }
                h.dispose();
                h.textarea.remove();
            }
        });
    });

    describe("2. Backspace into attachment tray", () => {
        it("Backspace at start with sel 0..0 and files attached moves into tray", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, attachmentCount: 2 });
            const { prevDefault } = pressKey(h, "Backspace");

            expect(prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { focusLastTile: 1 });
            expectState(h, { value: "a", selectionStart: 0, selectionEnd: 0 });
        });

        it("Backspace does not move into tray if caret > 0", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 1, selectionEnd: 1, attachmentCount: 2 });
            const { prevDefault } = pressKey(h, "Backspace");

            expect(prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "a" });
        });

        it("Backspace does not move into tray if selection is non-collapsed", () => {
            h = setupComposerKeys({ initialText: "abc", selectionStart: 0, selectionEnd: 2, attachmentCount: 2 });
            const { prevDefault } = pressKey(h, "Backspace");

            expect(prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "abc" });
        });

        it("Backspace does not move into tray if no files attached", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, attachmentCount: 0 });
            const { prevDefault } = pressKey(h, "Backspace");

            expect(prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "a" });
        });

        it("Backspace does not move into tray if focusLastTile is missing", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, attachmentCount: 2, hasFocusLastTile: false });
            const { prevDefault } = pressKey(h, "Backspace");

            expect(prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "a" });
        });

        it("other keys at start with attachments do not focus tray", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, attachmentCount: 2 });
            const { prevDefault } = pressKey(h, "Delete");

            expect(prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "a" });
        });

        it("exactly one file attached is enough to move into tray", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, attachmentCount: 1 });
            const { prevDefault } = pressKey(h, "Backspace");

            expect(prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { focusLastTile: 1 });
        });

        it("with no attachmentDraft at all, Backspace at start does not throw", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, hasAttachmentDraft: false });
            expect(() => pressKey(h, "Backspace")).not.toThrow();
            expectCounts(h, { focusLastTile: 0 });
        });
    });

    describe("3. PageUp and PageDown scrolling", () => {
        it("PageUp and PageDown are stopped when the box has nothing of its own to scroll", () => {
            h = setupComposerKeys({ initialText: "short" });
            setScrollDimensions(h.textarea, 100, 100);

            const resUp = pressKey(h, "PageUp");
            expect(resUp.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, {});

            const resDown = pressKey(h, "PageDown");
            expect(resDown.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, {});
        });

        it("PageUp and PageDown are left alone when the box can scroll", () => {
            h = setupComposerKeys({ initialText: "long\nlong\nlong" });
            setScrollDimensions(h.textarea, 300, 200);

            const resUp = pressKey(h, "PageUp");
            expect(resUp.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});

            const resDown = pressKey(h, "PageDown");
            expect(resDown.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
        });

        it("other keys are not swallowed by PageUp/Down scroll check", () => {
            h = setupComposerKeys({ initialText: "test" });
            setScrollDimensions(h.textarea, 100, 100);

            const resHome = pressKey(h, "Home");
            expect(resHome.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
        });
    });

    describe("4. Ghost-text suggestion", () => {
        it("Tab and ArrowRight take suggestion only in empty box and count it once without sending", () => {
            h = setupComposerKeys({ initialText: "", visibleSuggestion: "suggested prompt", draftBlockId: "block-1" });

            const resTab = pressKey(h, "Tab");
            expect(resTab.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { suggestionTaken: 1, typing: 1, sendMessage: 0 });
            expect(feedbackHub.noteSuggestionTaken).toHaveBeenCalledWith("block-1");
            expectState(h, { value: "suggested prompt", selectionStart: 16, selectionEnd: 16 });

            // Clear and try ArrowRight
            h.textarea.value = "";
            h.textarea.setSelectionRange(0, 0);
            const resArrow = pressKey(h, "ArrowRight");
            expect(resArrow.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { suggestionTaken: 2, typing: 2, sendMessage: 0 });
            expectState(h, { value: "suggested prompt", selectionStart: 16, selectionEnd: 16 });
        });

        it("suggestion is not accepted if box is not empty", () => {
            h = setupComposerKeys({ initialText: "abc", visibleSuggestion: "suggested prompt", draftBlockId: "block-1" });

            const resTab = pressKey(h, "Tab");
            expect(resTab.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "abc" });

            const resArrow = pressKey(h, "ArrowRight");
            expect(resArrow.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "abc" });
        });

        it("Tab/ArrowRight does not accept when no visible suggestion exists", () => {
            h = setupComposerKeys({ initialText: "", visibleSuggestion: undefined });

            const resTab = pressKey(h, "Tab");
            expect(resTab.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "" });

            const resArrow = pressKey(h, "ArrowRight");
            expect(resArrow.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "" });
        });

        it("Enter in an empty box with a suggestion does not take it", () => {
            h = setupComposerKeys({ initialText: "", visibleSuggestion: "suggested prompt" });
            const { prevDefault } = pressKey(h, "Enter");

            expect(prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { suggestionTaken: 0, sendMessage: 0 });
            expectState(h, { value: "" });
        });

        it("a box with only blanks does not take suggestion on Tab or ArrowRight", () => {
            h = setupComposerKeys({ initialText: "   ", visibleSuggestion: "suggested prompt" });
            const resTab = pressKey(h, "Tab");
            expect(resTab.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { suggestionTaken: 0 });
            expectState(h, { value: "   " });

            const resArrow = pressKey(h, "ArrowRight");
            expect(resArrow.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { suggestionTaken: 0 });
            expectState(h, { value: "   " });
        });

        it("with no draftBlockId, suggestion is taken but not counted", () => {
            h = setupComposerKeys({ initialText: "", visibleSuggestion: "suggested prompt", draftBlockId: undefined });
            const { prevDefault } = pressKey(h, "Tab");

            expect(prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { suggestionTaken: 0, typing: 1 });
            expect(feedbackHub.noteSuggestionTaken).not.toHaveBeenCalled();
            expectState(h, { value: "suggested prompt" });
        });

        it("suggestion starting with / fills in suggestion only and does not also accept autocomplete list entry", () => {
            const commands = [{ name: "history" }] as unknown as SlashCommand[];
            h = setupComposerKeys({
                initialText: "",
                visibleSuggestion: "/hist",
                completions: commands,
            });

            const resTab = pressKey(h, "Tab");
            expect(resTab.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 1, sendMessage: 0, suggestionTaken: 1 });
            expectState(h, { value: "/hist" });
        });
    });

    describe("5. Autocomplete / Command list", () => {
        const commands: SlashCommand[] = [
            { name: "help" },
            { name: "history" },
            { name: "hooks" },
        ] as unknown as SlashCommand[];

        it("ArrowDown and ArrowUp cycle index modulo length when open", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 0,
            });

            // ArrowDown: 0 -> 1
            const resDown1 = pressKey(h, "ArrowDown");
            expect(resDown1.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { autocompleteIndex: 1 });

            // ArrowDown: 1 -> 2
            const resDown2 = pressKey(h, "ArrowDown");
            expect(resDown2.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { autocompleteIndex: 2 });

            // ArrowDown: 2 -> 0 (wraps)
            const resDown3 = pressKey(h, "ArrowDown");
            expect(resDown3.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { autocompleteIndex: 0 });

            // ArrowUp: 0 -> 2 (wraps backward)
            const resUp1 = pressKey(h, "ArrowUp");
            expect(resUp1.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { autocompleteIndex: 2 });

            // ArrowUp: 2 -> 1
            const resUp2 = pressKey(h, "ArrowUp");
            expect(resUp2.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { autocompleteIndex: 1 });

            expectCounts(h, {});
        });

        it("ArrowDown in autocomplete does not step history while navigating", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 0,
                sentHistory: ["sent1", "sent2"],
                histPos: 0,
            });

            const res = pressKey(h, "ArrowDown");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { autocompleteIndex: 1, histPos: 0 });
        });

        it("Tab fills in completion without sending and closes dropdown", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 1, // "history"
            });

            const resTab = pressKey(h, "Tab");
            expect(resTab.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 1, sendMessage: 0 });
            expectState(h, { value: "/history ", autocompletePrefix: null });
        });

        it("Enter fills in completion, sends once, and closes dropdown", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 0, // "help"
            });

            const resEnter = pressKey(h, "Enter");
            expect(resEnter.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 2, sendMessage: 1, maskSuggestion: 1 });
            expect(h.callbacks.onSendMessage).toHaveBeenCalledWith("/help ");
            expectState(h, { value: "", autocompletePrefix: null });
        });

        it("Enter takes the selected row (index 1 of 3), not the first", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 1, // "history"
            });

            const res = pressKey(h, "Enter");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 2, sendMessage: 1, maskSuggestion: 1 });
            expect(h.callbacks.onSendMessage).toHaveBeenCalledWith("/history ");
            expectState(h, { value: "", autocompletePrefix: null });
        });

        it("Enter with an index past the list sends nothing", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 99,
            });

            const res = pressKey(h, "Enter");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { sendMessage: 0 });
            expectState(h, { value: "/h" });
        });

        it("Shift+Enter with list open fills in completion and sends", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
                autocompleteIndex: 0,
            });

            const res = pressKey(h, "Enter", { shiftKey: true });
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 2, sendMessage: 1, maskSuggestion: 1 });
            expect(h.callbacks.onSendMessage).toHaveBeenCalledWith("/help ");
            expectState(h, { value: "", autocompletePrefix: null });
        });

        it("Escape closes dropdown without clearing text or stopping agent", () => {
            h = setupComposerKeys({
                initialText: "/h",
                autocompletePrefix: "h",
                completions: commands,
            });

            const resEsc = pressKey(h, "Escape");
            expect(resEsc.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { stopAgent: 0 });
            expectState(h, { value: "/h", autocompletePrefix: null });
        });

        it("when dropdown is closed or matches empty, keys do their normal work", () => {
            // Closed list
            h = setupComposerKeys({ initialText: "plain text", autocompletePrefix: null, completions: commands });
            const resEnter = pressKey(h, "Enter");
            expect(resEnter.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { sendMessage: 1, typing: 1, maskSuggestion: 1 });
            expect(h.callbacks.onSendMessage).toHaveBeenCalledWith("plain text");

            h.dispose();
            h.textarea.remove();

            // Open prefix with 0 matches
            h = setupComposerKeys({ initialText: "/zzz", autocompletePrefix: "zzz", completions: [] });
            const resEsc = pressKey(h, "Escape");
            expect(resEsc.prevDefault).toHaveBeenCalledTimes(1);
            // With no autocomplete matches, Escape acts as normal Esc-clear!
            expectCounts(h, { typing: 1, stopAgent: 0 });
            expectState(h, { value: "", escClearedDraft: "/zzz" });
        });
    });

    describe("6. Ctrl+R history search", () => {
        it("a plain r without Ctrl does not open history search", () => {
            h = setupComposerKeys({ historyAgent: "my-agent" });
            const res = pressKey(h, "r");

            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { historySearch: 0 });
            expect(h.setHistorySearch).not.toHaveBeenCalled();
        });

        it("Ctrl+R opens history search only when historyAgent is set and no extra modifiers", () => {
            h = setupComposerKeys({ historyAgent: "my-agent" });
            const res = pressKey(h, "r", { ctrlKey: true });

            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { historySearch: 1 });
            expect(h.setHistorySearch).toHaveBeenCalledWith(true);
        });

        it("Ctrl+R does not open history search if historyAgent is null", () => {
            h = setupComposerKeys({ historyAgent: null });
            const res = pressKey(h, "r", { ctrlKey: true });

            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { historySearch: 0 });
        });

        it("Ctrl+R with Shift, Alt, or Meta does not open history search", () => {
            h = setupComposerKeys({ historyAgent: "my-agent" });

            expect(pressKey(h, "r", { ctrlKey: true, shiftKey: true }).prevDefault).not.toHaveBeenCalled();
            expect(pressKey(h, "r", { ctrlKey: true, altKey: true }).prevDefault).not.toHaveBeenCalled();
            expect(pressKey(h, "r", { ctrlKey: true, metaKey: true }).prevDefault).not.toHaveBeenCalled();
            expect(pressKey(h, "r", { metaKey: true }).prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { historySearch: 0 });
        });

        it("Ctrl+other letter does not open history search", () => {
            h = setupComposerKeys({ historyAgent: "my-agent" });
            const res = pressKey(h, "f", { ctrlKey: true });

            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { historySearch: 0 });
        });
    });

    describe("7. Recalling latest queued message", () => {
        it("ArrowUp in empty box recalls latest queued message immediately", () => {
            const recalled: Recalled = { text: "recalled text", attachments: [{ id: "a1", name: "f.png" }] };
            h = setupComposerKeys({
                initialText: "",
                onRecallLatestQueued: () => recalled,
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { recallQueued: 1, typing: 1 });
            expectState(h, { value: "recalled text" });
            expect(h.attachmentDraft.restoreRefs).toHaveBeenCalledWith(recalled.attachments);
        });

        it("recalled message stops ArrowUp from walking sent history", () => {
            h = setupComposerKeys({
                initialText: "",
                sentHistory: ["sent1", "sent2"],
                histPos: 2,
                historyAgent: null,
                onRecallLatestQueued: () => ({ text: "recalled" }),
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            // Text recalled, histPos remains 2 (not stepped to 1)
            expectState(h, { value: "recalled", histPos: 2 });
        });

        it("ArrowUp in empty box recalls promise and preserves text typed since", async () => {
            let resolveRecall!: (r: Recalled | null) => void;
            const promise = new Promise<Recalled | null>((resolve) => {
                resolveRecall = resolve;
            });

            h = setupComposerKeys({
                initialText: "",
                onRecallLatestQueued: () => promise,
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { recallQueued: 1 });

            // User types while waiting
            h.textarea.value = "typed while waiting";
            resolveRecall({ text: "async queued" });
            await promise;

            expectState(h, { value: "async queued\n\ntyped while waiting" });
        });

        it("null recall changes nothing and does not stop the key if nothing else took it", () => {
            h = setupComposerKeys({
                initialText: "",
                historyAgent: null,
                onRecallLatestQueued: () => null,
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { recallQueued: 1 });
            expectState(h, { value: "" });
        });

        it("ArrowUp in non-empty box does not recall queued message", () => {
            h = setupComposerKeys({
                initialText: "not empty",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["sent msg"],
                histPos: 1,
                historyAgent: null,
                onRecallLatestQueued: () => ({ text: "queued" }),
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { recallQueued: 0, typing: 1 });
            // History walk stepped back instead!
            expectState(h, { value: "sent msg", histPos: 0 });
        });

        it("ArrowDown in an empty box does not recall queued message", () => {
            h = setupComposerKeys({
                initialText: "",
                onRecallLatestQueued: () => ({ text: "queued" }),
            });

            const res = pressKey(h, "ArrowDown");
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { recallQueued: 0 });
            expectState(h, { value: "" });
        });

        it("recall promise that answers null changes nothing, also with text typed meanwhile", async () => {
            let resolveRecall!: (r: Recalled | null) => void;
            const promise = new Promise<Recalled | null>((resolve) => {
                resolveRecall = resolve;
            });

            h = setupComposerKeys({
                initialText: "",
                onRecallLatestQueued: () => promise,
            });

            pressKey(h, "ArrowUp");
            h.textarea.value = "typed meanwhile";
            resolveRecall(null);
            await promise;

            expectState(h, { value: "typed meanwhile" });
        });

        it("recalled message with empty attachments list does not call restoreRefs", () => {
            h = setupComposerKeys({
                initialText: "",
                onRecallLatestQueued: () => ({ text: "recalled", attachments: [] }),
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { recallQueued: 1, typing: 1 });
            expectState(h, { value: "recalled" });
            expect(h.attachmentDraft.restoreRefs).not.toHaveBeenCalled();
        });
    });

    describe("8. Sent-message history walk", () => {
        it("ArrowUp only walks when caret is at start; walks back through entries and stashes draft", () => {
            h = setupComposerKeys({
                initialText: "current draft",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["first", "second", "third"],
                histPos: 3,
                historyAgent: "agent-1",
            });

            // ArrowUp: 3 -> 2 ("third")
            const res1 = pressKey(h, "ArrowUp");
            expect(res1.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "third", histPos: 2, histDraft: "current draft", selectionStart: 0, selectionEnd: 0 });
            expectCounts(h, { typing: 1, loadOlderHistory: 1 });

            // ArrowUp: 2 -> 1 ("second")
            const res2 = pressKey(h, "ArrowUp");
            expect(res2.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "second", histPos: 1, selectionStart: 0, selectionEnd: 0 });

            // ArrowUp: 1 -> 0 ("first")
            const res3 = pressKey(h, "ArrowUp");
            expect(res3.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "first", histPos: 0, selectionStart: 0, selectionEnd: 0 });

            // ArrowUp at 0 does nothing
            const res4 = pressKey(h, "ArrowUp");
            expect(res4.prevDefault).not.toHaveBeenCalled();
            expectState(h, { value: "first", histPos: 0 });
        });

        it("ArrowUp twice from typed draft keeps original typed draft, and ArrowDown brings it back", () => {
            h = setupComposerKeys({
                initialText: "typed draft",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["entry1", "entry2"],
                histPos: 2,
            });

            // ArrowUp 1: steps to entry2, stashes hist.draft = "typed draft"
            pressKey(h, "ArrowUp");
            expectState(h, { value: "entry2", histPos: 1, histDraft: "typed draft" });

            // ArrowUp 2: steps to entry1; hist.draft remains "typed draft" (navigating was true)
            pressKey(h, "ArrowUp");
            expectState(h, { value: "entry1", histPos: 0, histDraft: "typed draft" });

            // ArrowDown 1: steps forward to entry2
            pressKey(h, "ArrowDown");
            expectState(h, { value: "entry2", histPos: 1 });

            // ArrowDown 2: steps forward to live draft
            pressKey(h, "ArrowDown");
            expectState(h, { value: "typed draft", histPos: 2 });
        });

        it("ArrowUp does not walk history when caret is not at start", () => {
            h = setupComposerKeys({
                initialText: "text",
                selectionStart: 2,
                selectionEnd: 2,
                sentHistory: ["msg"],
                histPos: 1,
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, {});
            expectState(h, { value: "text", histPos: 1 });
        });

        it("ArrowDown walks forward and restores live draft with caret at end", () => {
            h = setupComposerKeys({
                initialText: "first",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["first", "second"],
                histPos: 0,
                histDraft: "saved draft",
            });

            // Single line entry: ArrowDown from start works
            const res1 = pressKey(h, "ArrowDown");
            expect(res1.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "second", histPos: 1, selectionStart: 0, selectionEnd: 0 });

            // From second entry, walk forward to live draft
            const res2 = pressKey(h, "ArrowDown");
            expect(res2.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "saved draft", histPos: 2, selectionStart: 11, selectionEnd: 11 });

            // Past live draft, ArrowDown does nothing
            const res3 = pressKey(h, "ArrowDown");
            expect(res3.prevDefault).not.toHaveBeenCalled();
            expectState(h, { value: "saved draft", histPos: 2 });
        });

        it("ArrowDown on multiline entry only walks forward when caret is at the end", () => {
            h = setupComposerKeys({
                initialText: "line1\nline2",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["line1\nline2", "next"],
                histPos: 0,
                histDraft: "draft",
            });

            // At start of multiline: ArrowDown is NOT consumed (allows line navigation)
            const resStart = pressKey(h, "ArrowDown");
            expect(resStart.prevDefault).not.toHaveBeenCalled();
            expectState(h, { value: "line1\nline2", histPos: 0 });

            // Move caret to end of multiline
            h.textarea.setSelectionRange(11, 11);
            const resEnd = pressKey(h, "ArrowDown");
            expect(resEnd.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "next", histPos: 1 });
        });

        it("older pages requested near index 10 when historyAgent is set, and not when > 10 or null", () => {
            // histPos <= 10 with agent
            h = setupComposerKeys({
                initialText: "x",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: Array.from({ length: 20 }, (_, i) => `msg-${i}`),
                histPos: 10,
                historyAgent: "agent-x",
            });
            pressKey(h, "ArrowUp");
            expect(hub.loadOlderAgentHistory).toHaveBeenCalledWith("agent-x");

            h.dispose();
            h.textarea.remove();
            hub.loadOlderAgentHistory.mockClear();

            // histPos > 10
            h = setupComposerKeys({
                initialText: "x",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: Array.from({ length: 20 }, (_, i) => `msg-${i}`),
                histPos: 15,
                historyAgent: "agent-x",
            });
            pressKey(h, "ArrowUp");
            expect(hub.loadOlderAgentHistory).not.toHaveBeenCalled();

            h.dispose();
            h.textarea.remove();
            hub.loadOlderAgentHistory.mockClear();

            // historyAgent is null
            h = setupComposerKeys({
                initialText: "x",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: Array.from({ length: 20 }, (_, i) => `msg-${i}`),
                histPos: 5,
                historyAgent: null,
            });
            pressKey(h, "ArrowUp");
            expect(hub.loadOlderAgentHistory).not.toHaveBeenCalled();
        });

        it("position 11 does not ask for older page, position 10 does", () => {
            // Position 11
            h = setupComposerKeys({
                initialText: "x",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: Array.from({ length: 20 }, (_, i) => `msg-${i}`),
                histPos: 11,
                historyAgent: "agent-1",
            });
            pressKey(h, "ArrowUp");
            expect(hub.loadOlderAgentHistory).not.toHaveBeenCalled();

            h.dispose();
            h.textarea.remove();
            hub.loadOlderAgentHistory.mockClear();

            // Position 10
            h = setupComposerKeys({
                initialText: "x",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: Array.from({ length: 20 }, (_, i) => `msg-${i}`),
                histPos: 10,
                historyAgent: "agent-1",
            });
            pressKey(h, "ArrowUp");
            expect(hub.loadOlderAgentHistory).toHaveBeenCalledWith("agent-1");
        });

        it("ArrowDown at position 10 or lower with caret at start does not ask for older page", () => {
            h = setupComposerKeys({
                initialText: "first",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["first", "second"],
                histPos: 0,
                historyAgent: "agent-1",
            });

            pressKey(h, "ArrowDown");
            expect(hub.loadOlderAgentHistory).not.toHaveBeenCalled();
        });

        it("modified arrow keys do not walk history", () => {
            h = setupComposerKeys({
                initialText: "test",
                selectionStart: 0,
                selectionEnd: 0,
                sentHistory: ["msg1"],
                histPos: 1,
            });

            for (const mod of [{ shiftKey: true }, { ctrlKey: true }, { altKey: true }, { metaKey: true }]) {
                const res = pressKey(h, "ArrowUp", mod);
                expect(res.prevDefault).not.toHaveBeenCalled();
                expectState(h, { value: "test", histPos: 1 });
            }
        });
    });

    describe("9. Undo (Ctrl+Z, Cmd+Z)", () => {
        it("a plain z without Ctrl/Cmd does not bring back Esc-cleared draft", () => {
            h = setupComposerKeys({ initialText: "draft" });
            pressKey(h, "Escape");
            expectState(h, { value: "", escClearedDraft: "draft", undoWhile: "" });

            const res = pressKey(h, "z");
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectState(h, { value: "", escClearedDraft: "draft" });
        });

        it("Ctrl+Z with Caps Lock (key uppercase Z, no Shift) undoes too", () => {
            h = setupComposerKeys({ initialText: "draft" });
            pressKey(h, "Escape");
            expectState(h, { value: "", escClearedDraft: "draft", undoWhile: "" });

            const res = pressKey(h, "Z", { ctrlKey: true, shiftKey: false });
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "draft" });
        });

        it("an empty kept draft (empty string) is restored by Ctrl+Z", () => {
            h = setupComposerKeys({ initialText: "picked search result" });
            h.ctx.escClearedDraft = "";
            h.ctx.undoWhile = "picked search result";

            const res = pressKey(h, "z", { ctrlKey: true });
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "" });
        });

        it("restores Esc-cleared draft while text matches undoWhile and prevents default", () => {
            h = setupComposerKeys({ initialText: "cleared draft" });
            // Esc clears it and sets escClearedDraft & undoWhile
            pressKey(h, "Escape");
            expectState(h, { value: "", escClearedDraft: "cleared draft", undoWhile: "" });

            // Ctrl+Z restores it
            const resCtrlZ = pressKey(h, "z", { ctrlKey: true });
            expect(resCtrlZ.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "cleared draft" });

            // Re-clear and try Cmd+Z (metaKey)
            pressKey(h, "Escape");
            expectState(h, { value: "", escClearedDraft: "cleared draft", undoWhile: "" });
            const resCmdZ = pressKey(h, "z", { metaKey: true });
            expect(resCmdZ.prevDefault).toHaveBeenCalledTimes(1);
            expectState(h, { value: "cleared draft" });
        });

        it("falls through to native undo (no preventDefault) when box text does not match undoWhile", () => {
            h = setupComposerKeys({ initialText: "draft" });
            pressKey(h, "Escape");
            expectState(h, { value: "", escClearedDraft: "draft", undoWhile: "" });

            // User typed something new
            h.textarea.value = "new text";
            const res = pressKey(h, "z", { ctrlKey: true });
            expect(res.prevDefault).not.toHaveBeenCalled();
            // Value unchanged by custom undo
            expectState(h, { value: "new text" });
        });

        it("falls through to native undo when no Esc-cleared snapshot exists", () => {
            h = setupComposerKeys({ initialText: "" });
            const res = pressKey(h, "z", { ctrlKey: true });
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectState(h, { value: "" });
        });

        it("Ctrl+Shift+Z or Alt+Z are not handled by keyUndo", () => {
            h = setupComposerKeys({ initialText: "draft" });
            pressKey(h, "Escape");

            const resShift = pressKey(h, "z", { ctrlKey: true, shiftKey: true });
            expect(resShift.prevDefault).not.toHaveBeenCalled();

            const resAlt = pressKey(h, "z", { ctrlKey: true, altKey: true });
            expect(resAlt.prevDefault).not.toHaveBeenCalled();
        });
    });

    describe("10. Escape", () => {
        it("on a sent message being looked at goes back to what was being typed, with the shown text for undo", () => {
            h = setupComposerKeys({ initialText: "a", sentHistory: ["a", "b"], histPos: 0, histDraft: "draft" });

            const res = pressKey(h, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 1, stopAgent: 0 });
            expectState(h, { value: "draft", escClearedDraft: "a", undoWhile: "draft", histPos: 2, histDraft: "" });
        });

        it("with non-empty text clears box, snapshots for undo, resets history pos, and does NOT stop agent", () => {
            h = setupComposerKeys({
                initialText: "  some text  ",
                sentHistory: ["a", "b"],
                histPos: 0,
            });

            const res = pressKey(h, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { typing: 1, stopAgent: 0 });
            expect(h.setIsBangCmd).toHaveBeenCalledWith(false);
            expectState(h, {
                value: "",
                escClearedDraft: "  some text  ",
                undoWhile: "",
                histPos: 2,
                histDraft: "",
            });
        });

        it("with empty box calls onStopAgent once and stops the key when onStopAgent returns true/undefined", () => {
            h = setupComposerKeys({ initialText: "", onStopAgentReturn: true });

            const res = pressKey(h, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { stopAgent: 1 });
        });

        it("with whitespace-only box calls onStopAgent and stops the key", () => {
            h = setupComposerKeys({ initialText: "   \t  ", onStopAgentReturn: undefined });

            const res = pressKey(h, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { stopAgent: 1 });
        });

        it("when onStopAgent returns false (nothing to stop), Escape is not prevented", () => {
            h = setupComposerKeys({ initialText: "", onStopAgentReturn: false });

            const res = pressKey(h, "Escape");
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { stopAgent: 1 });
        });

        it("Escape in empty box with no onStopAgent does not throw and is stopped", () => {
            h = setupComposerKeys({ initialText: "", hasOnStopAgent: false });
            const res = pressKey(h, "Escape");

            expect(res.prevDefault).toHaveBeenCalledTimes(1);
        });
    });

    describe("11. Precedence and ordering of handlers", () => {
        it("IME composition overrides Enter and Escape", () => {
            h = setupComposerKeys({ initialText: "text" });
            const resEnter = pressKey(h, "Enter", { isComposing: true });
            expect(resEnter.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { sendMessage: 0 });

            const resEsc = pressKey(h, "Escape", { keyCode: 229 });
            expect(resEsc.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { stopAgent: 0 });
            expectState(h, { value: "text" });
        });

        it("autocomplete open with matches takes ArrowUp instead of queued recall or history walk", () => {
            const commands = [{ name: "cmd1" }, { name: "cmd2" }] as unknown as SlashCommand[];
            h = setupComposerKeys({
                initialText: "",
                autocompletePrefix: "c",
                completions: commands,
                autocompleteIndex: 1,
                sentHistory: ["old-msg"],
                histPos: 1,
                onRecallLatestQueued: () => ({ text: "queued" }),
            });

            const res = pressKey(h, "ArrowUp");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            // Index cycled in autocomplete, NOT recall queued, NOT history walk!
            expectState(h, { autocompleteIndex: 0, value: "" });
            expectCounts(h, { recallQueued: 0 });
        });

        it("autocomplete open with matches takes Escape to close list without clearing text", () => {
            const commands = [{ name: "cmd1" }] as unknown as SlashCommand[];
            h = setupComposerKeys({
                initialText: "/cmd",
                autocompletePrefix: "cmd",
                completions: commands,
            });

            const res = pressKey(h, "Escape");
            expect(res.prevDefault).toHaveBeenCalledTimes(1);
            expectCounts(h, { stopAgent: 0 });
            // Text preserved!
            expectState(h, { value: "/cmd", autocompletePrefix: null });
        });

        it("modified arrow is ignored before Backspace to tray", () => {
            h = setupComposerKeys({ initialText: "a", selectionStart: 0, selectionEnd: 0, attachmentCount: 1 });
            const res = pressKey(h, "ArrowUp", { shiftKey: true });
            expect(res.prevDefault).not.toHaveBeenCalled();
            expectCounts(h, { focusLastTile: 0 });
        });
    });

    describe("12. Missing textarea element", () => {
        it("keys do not throw when textarea is undefined", () => {
            h = setupComposerKeys();
            h.ctx.textarea = () => undefined;

            for (const key of ["Enter", "Escape", "ArrowUp", "ArrowDown", "Backspace", "Tab", "PageUp", "PageDown", "z"]) {
                expect(() => pressKey(h, key)).not.toThrow();
                expect(() => pressKey(h, key, { ctrlKey: true })).not.toThrow();
            }
        });
    });
});
