// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A ConfirmPanel inside a popover (the version panel's "Remove window" and "Delete workspace" questions) is the
 * innermost open thing, so Escape cancels the question and leaves the popover and its list open. The popover takes
 * Escape on the window in the capture phase, so it has to stand aside for it.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@floating-ui/dom", () => ({ autoUpdate: vi.fn(() => vi.fn()) }));
vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined,
    usePaneOverlay: vi.fn(),
}));
vi.mock("@/app/util/menu-position", () => ({
    computeMenuPosition: vi.fn(async () => ({ style: { position: "fixed", left: "0px", top: "0px" } })),
}));

import { AnchoredPopover } from "./anchored-popover";
import { ConfirmPanel } from "./ui/ConfirmPanel";

afterEach(cleanup);

function panelWithQuestion() {
    const onDismiss = vi.fn();
    const onCancel = vi.fn();
    const anchor = document.createElement("button");
    document.body.appendChild(anchor);
    const [asking, setAsking] = createSignal(true);
    render(() => (
        <AnchoredPopover anchor={anchor} placement="top-end" onDismiss={onDismiss} class="my-panel">
            <button class="row">A window</button>
            <Show when={asking()}>
                <ConfirmPanel
                    title="Remove it?"
                    confirmLabel="Remove"
                    cancelLabel="Cancel"
                    onConfirm={() => undefined}
                    onCancel={() => {
                        onCancel();
                        setAsking(false);
                    }}
                />
            </Show>
        </AnchoredPopover>
    ));
    const question = () => document.querySelector<HTMLElement>(".ui-confirm-panel");
    return { onDismiss, onCancel, question };
}

describe("Escape on a confirm inside a popover", () => {
    it("cancels the confirm only, and the next Escape closes the popover", () => {
        const { onDismiss, onCancel, question } = panelWithQuestion();

        fireEvent.keyDown(question()!, { key: "Escape" });

        expect(onCancel).toHaveBeenCalledTimes(1);
        expect(onDismiss).not.toHaveBeenCalled();
        expect(question()).toBeNull();

        fireEvent.keyDown(document.querySelector(".row")!, { key: "Escape" });
        expect(onDismiss).toHaveBeenCalledWith("escape");
    });

    it("does the same from one of its buttons", () => {
        const { onDismiss, onCancel, question } = panelWithQuestion();

        fireEvent.keyDown(question()!.querySelector("button")!, { key: "Escape" });

        expect(onCancel).toHaveBeenCalledTimes(1);
        expect(onDismiss).not.toHaveBeenCalled();
    });
});
