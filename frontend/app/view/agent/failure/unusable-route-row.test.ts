// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import type { AgentFailure } from "@/types/rpc/AgentFailure";

const hub = vi.hoisted(() => ({ stored: undefined as unknown as () => unknown, setMeta: vi.fn(async () => {}) }));
vi.mock("@/app/store/global", () => ({ getBlockMetaKeyAtom: () => hub.stored }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: hub.setMeta }));

import { dropUnusableRouteFailure, watchUnusableRouteRow } from "./unusable-route-row";

const gated = { code: "route_refused", title: "t", detail: "model route can't be used: its saved route can't be read.", retryable: true } as AgentFailure;
const refused = { ...gated, detail: "bedrock refused the request" } as AgentFailure;

function mount(initial: AgentFailure | null, showing: AgentFailure | null) {
    const dispatchPane = vi.fn();
    return createRoot((dispose) => {
        const [stored, setStored] = createSignal<AgentFailure | null>(initial);
        hub.stored = stored;
        watchUnusableRouteRow("b", { dispatchPane }, () => (showing ? { data: showing } : null) as never);
        return { dispatchPane, setStored, dispose };
    });
}

describe("dropUnusableRouteFailure", () => {
    it("clears the stored failure only when it is the saved route's", async () => {
        hub.stored = () => refused;
        await dropUnusableRouteFailure("b");
        expect(hub.setMeta).not.toHaveBeenCalled();
        hub.stored = () => gated;
        await dropUnusableRouteFailure("b");
        expect(hub.setMeta).toHaveBeenCalledWith("b", { "agent:last_failure": null });
    });
});

describe("watchUnusableRouteRow", () => {
    it("takes the row down when the stored failure is cleared", async () => {
        const m = mount(gated, gated);
        m.dispatchPane.mockClear();
        m.setStored(null);
        await Promise.resolve();
        expect(m.dispatchPane).toHaveBeenCalledWith(expect.objectContaining({ type: "FailureCleared", onlyCode: "route_refused" }));
        m.dispose();
    });

    it("leaves a route's own refusal where it is", async () => {
        const m = mount(refused, refused);
        m.dispatchPane.mockClear();
        m.setStored(null);
        await Promise.resolve();
        expect(m.dispatchPane).not.toHaveBeenCalled();
        m.dispose();
    });
});
