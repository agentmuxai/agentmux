// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** Replacing a pane asks an Editor in it about its unsaved text before the pane goes. */
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ ask: vi.fn<(ids: readonly string[]) => Promise<boolean>>() }));

vi.mock("@/app/element/confirm-modal", () => ({
    ConfirmModal: (props: { onConfirm: () => void }) => <button onClick={() => props.onConfirm()}>replace</button>,
}));
vi.mock("@/app/i18n/i18n", () => ({ t: (key: string) => key }));
vi.mock("@/app/store/block-layout-actions", () => ({ tabsOfPane: (id: string) => [id, `${id}-editor`] }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ askBeforeMoving: h.ask }));

import { ReplacePaneConfirm } from "./replace-pane-confirm";

let dispose: (() => void) | undefined;
const replaced = vi.fn();
const closed = vi.fn();

async function confirm(): Promise<void> {
    const root = document.body.appendChild(document.createElement("div"));
    dispose = render(() => <ReplacePaneConfirm blockId="b1" onConfirm={replaced} close={closed} />, root);
    root.querySelector("button")!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
    h.ask.mockReset();
    replaced.mockReset();
    closed.mockReset();
});
afterEach(() => {
    dispose?.();
    document.body.innerHTML = "";
});

describe("ReplacePaneConfirm", () => {
    it("leaves the pane when its unsaved text is kept", async () => {
        h.ask.mockResolvedValue(false);
        await confirm();
        expect(h.ask).toHaveBeenCalledWith(["b1", "b1-editor"]);
        expect(closed).toHaveBeenCalled();
        expect(replaced).not.toHaveBeenCalled();
    });

    it("replaces the pane when nothing is unsaved, or the text is to be dropped", async () => {
        h.ask.mockResolvedValue(true);
        await confirm();
        expect(replaced).toHaveBeenCalledOnce();
    });
});
