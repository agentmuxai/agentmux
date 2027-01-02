// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A message still being written is not lost by looking back through the sent ones. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ drafts: new Map<string, string>() }));
vi.mock("@/app/store/rpc-api", async (orig) => {
    const real = (await orig()) as { RpcApi: Record<string, unknown> };
    return {
        ...real,
        RpcApi: {
            ...real.RpcApi,
            AgentInputDraftCommand: async (_c: unknown, d: { agent_id: string; text?: string }) => {
                if (d.text !== undefined) hub.drafts.set(d.agent_id, d.text);
                return { text: hub.drafts.get(d.agent_id) ?? null };
            },
            AgentInputHistoryCommand: () => Promise.resolve({ entries: [] }),
            AgentInputHistoryAppendCommand: () => Promise.resolve({}),
        },
    };
});

import { AgentFooter } from "./AgentFooter";
import type { AgentViewModel } from "../agent-model";
import { getComposerDraft, getStashedDraft } from "../reload-persistence";

afterEach(() => cleanup());

const DRAFT = "a long message still being written";
let seq = 0;

/** A box whose agent has one sent message, with `DRAFT` typed and the caret at its start. */
function typed() {
    const blockId = `draft-history-${seq++}`;
    const agentId = `agent-${blockId}`;
    const sent = vi.fn();
    const vm = {
        blockId,
        blockAtom: () => ({ meta: { agentId } }) as any,
        voiceTargetRef: { current: null },
        focusTargetRef: { current: null },
    } as unknown as AgentViewModel;
    const mount = () => {
        render(() => <AgentFooter agentName="Test" viewModel={vm} onSendMessage={sent} />);
        return screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
    };
    const ta = mount();
    type(ta, "an older message");
    fireEvent.keyDown(ta, { key: "Enter" });
    type(ta, DRAFT);
    ta.setSelectionRange(0, 0);
    return { ta, sent, blockId, agentId, mount };
}

function type(ta: HTMLTextAreaElement, text: string) {
    ta.value = text;
    fireEvent.input(ta);
}
const up = (ta: HTMLTextAreaElement) => fireEvent.keyDown(ta, { key: "ArrowUp" });
const escape = (ta: HTMLTextAreaElement) => fireEvent.keyDown(ta, { key: "Escape" });

describe("looking back with a message half written", () => {
    it("keeps it as the box's draft while a sent message is shown", () => {
        const { ta, blockId } = typed();
        up(ta);
        expect(ta.value).toBe("an older message");
        expect(getComposerDraft(blockId)).toBe(DRAFT);
    });

    it("Escape goes back to it", () => {
        const { ta } = typed();
        up(ta);
        escape(ta);
        expect(ta.value).toBe(DRAFT);
    });

    it("is there when the pane is shown again after another tab", () => {
        const { ta, mount } = typed();
        up(ta);
        cleanup();
        expect(mount().value).toBe(DRAFT);
    });

    const sends = (sent: ReturnType<typeof vi.fn>, text: string) => sent.mock.calls.filter(([m]) => m === text).length;

    it("is sent once after the pane was shown again: Enter leaves the box empty", () => {
        const { ta, sent, mount } = typed();
        up(ta);
        cleanup();
        const back = mount();
        fireEvent.keyDown(back, { key: "Enter" });
        expect(back.value).toBe("");
        fireEvent.keyDown(back, { key: "Enter" });
        expect(sends(sent, DRAFT)).toBe(1);
    });

    it("is written to the store once, however much the shown message is edited", () => {
        const { ta } = typed();
        up(ta);
        const written = vi.spyOn(Storage.prototype, "setItem");
        for (const text of ["an older message,", "an older message, a", "an older message, ag", "an older message, aga"]) type(ta, text);
        const stashWrites = written.mock.calls.filter(([key]) => key.startsWith("agentmux:composer-stash:"));
        written.mockRestore();
        expect(stashWrites).toHaveLength(1);
    });

    it("is stored apart only once the sent message shown is edited", () => {
        const { ta, blockId } = typed();
        up(ta);
        expect(getStashedDraft(blockId)).toBe("");
        type(ta, "an older message, edited");
        expect(getStashedDraft(blockId)).toBe(DRAFT);
    });

    it.each([
        ["an older message, edited", `${DRAFT}\n\nan older message, edited`],
        ["", DRAFT],
    ])("goes with the pane to another window, which has only the agent's draft (%j in the box)", async (edit, there) => {
        const { ta, agentId } = typed();
        // The box has read the stored draft, as it has long before anyone can recall and edit: it writes from then on.
        await new Promise((done) => setTimeout(done));
        up(ta);
        type(ta, edit);
        cleanup();
        // Another window has nothing of its own for the pane: another block id stands for that here.
        const vm = {
            blockId: `${agentId}-moved`,
            blockAtom: () => ({ meta: { agentId } }) as any,
            voiceTargetRef: { current: null },
            focusTargetRef: { current: null },
        } as unknown as AgentViewModel;
        render(() => <AgentFooter agentName="Test" viewModel={vm} onSendMessage={() => {}} />);
        const moved = screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
        await vi.waitFor(() => expect(moved.value).toBe(there));
    });

    it.each([
        ["an older message, edited", `${DRAFT}\n\nan older message, edited`],
        ["", DRAFT],
    ])("is in the agent's draft when the window closes (%j in the box)", async (edit, kept) => {
        const { ta, agentId } = typed();
        await new Promise((done) => setTimeout(done));
        up(ta);
        type(ta, edit);
        // A quit, an upgrade or a closed window: the page goes, and what it kept for itself with it. Nothing unmounts.
        window.dispatchEvent(new Event("pagehide"));
        expect(hub.drafts.get(agentId)).toBe(kept);
    });

    it.each([
        ["sent itself", DRAFT, "Enter", ""],
        ["put back by a send", "an older message, edited", "Enter", DRAFT],
        ["put back by Escape", "an older message, edited", "Escape", DRAFT],
    ])("is not in the agent's draft twice, or still, once it was %s", async (_how, edit, key, kept) => {
        const { ta, agentId } = typed();
        await new Promise((done) => setTimeout(done));
        up(ta);
        type(ta, edit);
        fireEvent.keyDown(ta, { key });
        window.dispatchEvent(new Event("pagehide"));
        expect(hub.drafts.get(agentId)).toBe(kept);
    });

    it("keeps what was added to the stored draft since the edit, and shows it when the pane is shown again", async () => {
        const { ta, agentId, mount } = typed();
        up(ta);
        type(ta, "an older message, edited");
        await vi.waitFor(() => expect(hub.drafts.get(agentId)).toMatch(/an older message, edited$/));
        // As a Shut down does with what was still queued.
        hub.drafts.set(agentId, `${hub.drafts.get(agentId)}\n\nstill queued`);
        cleanup();
        const kept = `${DRAFT}\n\nan older message, edited\n\nstill queued`;
        await vi.waitFor(() => expect(hub.drafts.get(agentId)).toBe(kept));
        const back = mount();
        await vi.waitFor(() => expect(back.value).toBe("an older message, edited\n\nstill queued"));
    });

    it("comes back after an edited sent message is sent, also after the pane was shown again", () => {
        const { ta, sent, mount } = typed();
        up(ta);
        type(ta, "an older message, edited");
        cleanup();
        const back = mount();
        expect(back.value).toBe("an older message, edited");
        fireEvent.keyDown(back, { key: "Enter" });
        expect(sent).toHaveBeenLastCalledWith("an older message, edited");
        expect(back.value).toBe(DRAFT);
        fireEvent.keyDown(back, { key: "Enter" });
        expect(back.value).toBe("");
        expect(sends(sent, DRAFT)).toBe(1);
    });

    it("is not put back when it is what was just sent", () => {
        const { ta, sent } = typed();
        up(ta);
        type(ta, DRAFT);
        fireEvent.keyDown(ta, { key: "Enter" });
        expect(ta.value).toBe("");
        expect(sends(sent, DRAFT)).toBe(1);
    });

    it("is marked as a command again when it is one", () => {
        const { ta } = typed();
        type(ta, "!ls -l");
        ta.setSelectionRange(0, 0);
        up(ta);
        expect(ta.classList.contains("bang-command")).toBe(false);
        fireEvent.keyDown(ta, { key: "Enter" });
        expect(ta.value).toBe("!ls -l");
        expect(ta.classList.contains("bang-command")).toBe(true);
    });

    it("is still reachable after the sent message was edited", () => {
        const { ta } = typed();
        up(ta);
        type(ta, "an older message, edited");
        escape(ta);
        expect(ta.value).toBe(DRAFT);
    });

    it("does not start another look back from an edited sent message, which would let the edit go", () => {
        const { ta, blockId } = typed();
        up(ta);
        type(ta, "an older message, edited");
        ta.setSelectionRange(0, 0);
        up(ta);
        fireEvent.keyDown(ta, { key: "ArrowDown" });
        expect(ta.value).toBe("an older message, edited");
        expect(getStashedDraft(blockId)).toBe(DRAFT);
    });

    it("can still look back from an edited message that was cleared, and keeps the draft", () => {
        const { ta } = typed();
        up(ta);
        type(ta, "");
        up(ta);
        expect(ta.value).toBe("an older message");
        escape(ta);
        expect(ta.value).toBe(DRAFT);
    });

    it("comes back once the recalled message is sent", () => {
        const { ta, sent } = typed();
        up(ta);
        fireEvent.keyDown(ta, { key: "Enter" });
        expect(sent).toHaveBeenLastCalledWith("an older message");
        expect(ta.value).toBe(DRAFT);
    });

    it("is cleared by Escape as before once it is back in the box", () => {
        const { ta } = typed();
        up(ta);
        escape(ta);
        escape(ta);
        expect(ta.value).toBe("");
    });
});
