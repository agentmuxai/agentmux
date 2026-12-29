// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Picking a Ctrl+R entry replaces the message being typed; Undo brings the typed message back. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./InputHistorySearch", () => ({
    InputHistorySearch: (p: { onDone: (text?: string) => void }) => (
        <button data-testid="pick" onClick={() => p.onDone("an older message")} />
    ),
}));
vi.mock("@/app/store/rpc-api", async (orig) => {
    const real = (await orig()) as { RpcApi: Record<string, unknown> };
    return {
        ...real,
        RpcApi: {
            ...real.RpcApi,
            AgentInputDraftCommand: () => Promise.resolve({ text: null }),
            AgentInputHistoryCommand: () => Promise.resolve({ entries: [] }),
        },
    };
});

import { AgentFooter } from "./AgentFooter";
import type { AgentViewModel } from "../agent-model";

afterEach(() => cleanup());

function typedThenPicked(blockId: string) {
    const vm = {
        blockId,
        blockAtom: () => ({ meta: { agentId: "undo-agent" } }) as any,
        voiceTargetRef: { current: null },
        focusTargetRef: { current: null },
    } as unknown as AgentViewModel;
    render(() => <AgentFooter agentName="Test" viewModel={vm} onSendMessage={vi.fn()} />);
    const ta = screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
    ta.value = "a long message still being written";
    fireEvent.input(ta);
    fireEvent.keyDown(ta, { key: "r", ctrlKey: true });
    fireEvent.click(screen.getByTestId("pick"));
    expect(ta.value).toBe("an older message");
    return ta;
}

describe("Undo after a Ctrl+R pick", () => {
    it("brings the typed message back", () => {
        const ta = typedThenPicked("undo-block-1");
        fireEvent.keyDown(ta, { key: "z", ctrlKey: true });
        expect(ta.value).toBe("a long message still being written");
    });

    it("leaves Undo to the browser once the picked entry is edited", () => {
        const ta = typedThenPicked("undo-block-2");
        ta.value = "an older message, edited";
        fireEvent.input(ta);
        const ev = new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true });
        ta.dispatchEvent(ev);
        expect(ev.defaultPrevented).toBe(false);
        expect(ta.value).toBe("an older message, edited");
    });
});
