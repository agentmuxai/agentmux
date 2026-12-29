// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A key a pop-up over the composer uses is used up: the composer under it never acts on the same press. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { JSX } from "solid-js";
import { AgentFooter } from "./AgentFooter";
import { BtwOverlay } from "./BtwOverlay";
import { SlashCommandPicker } from "./SlashCommandPicker";
import { SlashHelpPanel } from "./SlashHelpPanel";

afterEach(() => cleanup());
Element.prototype.scrollIntoView = () => {};

function withComposer(popup: () => JSX.Element) {
    const onStopAgent = vi.fn();
    const onSendMessage = vi.fn();
    render(() => (
        <div data-blockid="pane-1">
            {popup()}
            <AgentFooter agentName="Test" onStopAgent={onStopAgent} onSendMessage={onSendMessage} />
        </div>
    ));
    const ta = screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
    ta.focus();
    return { ta, onStopAgent, onSendMessage };
}

function press(el: Element, key: string) {
    el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
}

const picker = (onSelect: (v: string) => void, onDismiss: () => void) => () => (
    <SlashCommandPicker
        spec={{ title: "Model", choices: [{ value: "a", label: "Alpha" }, { value: "b", label: "Beta" }] }}
        onSelect={onSelect}
        onDismiss={onDismiss}
    />
);

describe("pop-ups over the composer keep their keys", () => {
    it("Escape on the /btw answer closes it and leaves the agent working", () => {
        const onClose = vi.fn();
        const { ta, onStopAgent } = withComposer(() => <BtwOverlay blockId="pane-1" askId={1} requestId={null} question="what?" error={null} onClose={onClose} />);
        press(ta, "Escape");
        expect(onClose).toHaveBeenCalledTimes(1);
        expect(onStopAgent).not.toHaveBeenCalled();
    });

    it("Escape on /help closes it and leaves the agent working", () => {
        const onClose = vi.fn();
        const { ta, onStopAgent } = withComposer(() => <SlashHelpPanel commands={[]} onInvoke={vi.fn()} onClose={onClose} />);
        press(ta, "Escape");
        expect(onClose).toHaveBeenCalledTimes(1);
        expect(onStopAgent).not.toHaveBeenCalled();
    });

    it("Escape on a picker dismisses it and leaves the agent working", () => {
        const onDismiss = vi.fn();
        const { ta, onStopAgent } = withComposer(picker(vi.fn(), onDismiss));
        press(ta, "Escape");
        expect(onDismiss).toHaveBeenCalledTimes(1);
        expect(onStopAgent).not.toHaveBeenCalled();
    });

    it("the arrows and Enter pick in the picker and neither fill nor send the composer", () => {
        const onSelect = vi.fn();
        const { ta, onSendMessage } = withComposer(picker(onSelect, vi.fn()));
        ta.value = "half typed";
        ta.setSelectionRange(0, 0);
        press(ta, "ArrowDown");
        press(ta, "Enter");
        expect(onSelect).toHaveBeenCalledWith("b");
        expect(onSendMessage).not.toHaveBeenCalled();
        expect(ta.value).toBe("half typed");
    });
});
