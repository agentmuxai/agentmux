// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** "Back" in a History tab: offered while the conversation has a pane, wherever that is, and gone when it has none. */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentViewModel } from "../agent-model";
import { AgentHistoryTabView } from "./AgentHistoryTabView";

type Meta = Record<string, unknown>;
const [conversation, setConversation] = createSignal<{ meta: Meta } | null>(null);
const [stack, setStack] = createSignal<string[]>([]);
const revealBlock = vi.hoisted(() => vi.fn(async () => ({ ok: true })));

vi.mock("@/app/util/reveal-block", () => ({ revealBlock }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: vi.fn() }));
vi.mock("@/app/store/global", () => ({
    pushNotification: vi.fn(),
    MOS: { makeORef: (kind: string, id: string) => `${kind}:${id}`, useMuxObjectValue: () => [conversation, () => false] },
}));
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ getNodeByBlockId: (id: string) => (stack().includes(id) ? { id: "node-1", data: { blockStack: stack() } } : null) }),
    setActiveBlockInStack: vi.fn(),
    openBlockInStack: vi.fn(),
}));
vi.mock("./AgentHistoryView", () => ({
    AgentHistoryView: (p: { onBackToConversation?: () => void }) => <>{p.onBackToConversation ? <button onClick={() => p.onBackToConversation?.()}>Back</button> : null}</>,
}));

const open = (meta: Meta = {}) => {
    const block = () => ({ meta: { "agent:historyTabFor": "a1", "agent:historySourceBlockId": "live", agentId: "a1", ...meta } });
    render(() => <AgentHistoryTabView model={{ blockId: "hist", blockAtom: block } as unknown as AgentViewModel} />);
};
const back = () => document.querySelector("button");

beforeEach(() => {
    vi.clearAllMocks();
    setConversation({ meta: { agentId: "a1" } });
    setStack(["live", "hist"]);
});
afterEach(cleanup);

describe("Back in a History tab", () => {
    it("is offered beside the conversation, and still when the tab has been moved to another pane", () => {
        open();
        expect(back()).not.toBeNull();
        setStack(["hist"]);
        expect(back()).not.toBeNull();
        back()!.click();
        expect(revealBlock).toHaveBeenCalledWith("live", expect.anything());
    });

    it("goes away when the conversation's pane is closed", () => {
        setStack(["hist"]);
        open();
        expect(back()).not.toBeNull();
        setConversation(null);
        expect(back()).toBeNull();
    });

    it("goes away while the agent runs with no pane, and is there again with the pane", () => {
        setStack(["hist"]);
        open();
        setConversation({ meta: { agentId: "a1", "agent:parked": true } });
        expect(back()).toBeNull();
        setConversation({ meta: { agentId: "a1" } });
        expect(back()).not.toBeNull();
    });

    it("goes away when that pane shows another agent by now", () => {
        setStack(["hist"]);
        open();
        setConversation({ meta: { agentId: "a2" } });
        expect(back()).toBeNull();
    });

    it("is not there for a History that was opened beside no conversation", () => {
        open({ "agent:historySourceBlockId": undefined });
        expect(back()).toBeNull();
    });
});
