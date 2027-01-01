// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it } from "vitest";
import type { DocumentNode } from "../../agent-model/types";
import { createOpenedEmpty } from "./conversation-at-open";

const row = (id: string): DocumentNode => ({ type: "markdown", id, content: "x" }) as DocumentNode;

const pane = (atOpen: DocumentNode[]) =>
    createRoot((dispose) => {
        const [loading, setLoading] = createSignal(true);
        const [nodes, setNodes] = createSignal<DocumentNode[]>([]);
        const openedEmpty = createOpenedEmpty(loading, nodes);
        setNodes(atOpen);
        setLoading(false);
        return { openedEmpty, setNodes, dispose };
    });

describe("createOpenedEmpty", () => {
    // The lost-history warning came back with a new agent's first message.
    it("stays true after the first message of a pane that opened with only its own notices", () => {
        const p = pane([row("system_notification_sign_in")]);
        expect(p.openedEmpty()).toBe(true);
        p.setNodes([row("system_notification_sign_in"), row("first-message")]);
        expect(p.openedEmpty()).toBe(true);
        p.dispose();
    });

    it("stays false for a pane that opened with a conversation", () => {
        const p = pane([row("earlier")]);
        expect(p.openedEmpty()).toBe(false);
        p.setNodes([]);
        expect(p.openedEmpty()).toBe(false);
        p.dispose();
    });
});
