// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A pane that changes agents: what one agent's composer held stays out of the next one's. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ info: vi.fn(), drafts: new Map<string, string>() }));
vi.mock("@/app/store/rpc-api", async (orig) => {
    const real = (await orig()) as { RpcApi: Record<string, unknown> };
    return {
        ...real,
        RpcApi: {
            ...real.RpcApi,
            AttachmentsInfoCommand: (...a: unknown[]) => hub.info(...a),
            AttachmentsCancelCommand: () => Promise.resolve(),
            AgentInputDraftCommand: (_c: unknown, req: { agent_id: string; text?: string }) =>
                Promise.resolve({ text: hub.drafts.get(req.agent_id) ?? null }),
            AgentInputHistoryCommand: () => Promise.resolve({ entries: [] }),
        },
    };
});

import { AgentFooter } from "./AgentFooter";
import type { AgentViewModel } from "../agent-model";
import { getAttachmentDraft } from "../attachments/attachment-draft";

afterEach(() => cleanup());

const ID = "f".repeat(64);

function open(blockId: string, agentId: string) {
    const vm = {
        blockId,
        blockAtom: () => ({ meta: { agentId } }) as any,
        voiceTargetRef: { current: null },
        focusTargetRef: { current: null },
    } as unknown as AgentViewModel;
    const view = render(() => <AgentFooter agentName="Test" viewModel={vm} onSendMessage={vi.fn()} />);
    const ta = screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
    return { ta, tray: getAttachmentDraft(blockId), close: view.unmount };
}

describe("AgentFooter when another agent takes the pane", () => {
    it("shows the new agent its own draft and an empty tray, and gives the first its files back", async () => {
        hub.info.mockResolvedValue({ items: [{ id: ID, name: "", mime: "image/png", bytes: 1200 }] });
        hub.drafts.set("agent-b", "what b was writing");

        const a = open("switch-block", "agent-a");
        const user = userEvent.setup();
        await user.click(a.ta);
        await user.type(a.ta, "for a only");
        await a.tray.restoreRefs([{ id: ID, name: "a.png" }]);
        a.close();

        const b = open("switch-block", "agent-b");
        await vi.waitFor(() => expect(b.ta.value).toBe("what b was writing"));
        expect(b.tray.refs()).toEqual([]);
        b.close();

        const again = open("switch-block", "agent-a");
        await vi.waitFor(() => expect(again.tray.refs()).toEqual([{ id: ID, name: "a.png" }]));
    });

    it("keeps everything when the same agent's pane is shown again", async () => {
        hub.info.mockResolvedValue({ items: [{ id: ID, name: "", mime: "image/png", bytes: 1200 }] });

        const first = open("same-block", "agent-c");
        const user = userEvent.setup();
        await user.click(first.ta);
        await user.type(first.ta, "half a thought");
        await first.tray.restoreRefs([{ id: ID, name: "c.png" }]);
        first.close();

        const second = open("same-block", "agent-c");
        expect(second.ta.value).toBe("half a thought");
        expect(second.tray.refs()).toEqual([{ id: ID, name: "c.png" }]);
    });
});
