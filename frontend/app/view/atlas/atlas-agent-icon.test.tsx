// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The icon on an Atlas agent node: the same harness-plus-model pair the pane header, pane tab and Swarm rows draw,
 * resolved from the agent's live runtime facts, and following a model or harness change with no reload.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ModelFacts } from "@/app/agent-model/model-tag";
import type { AtlasAgent } from "./atlas-graph";

// The live runtime row the icon follows, as the store would give it; a test changes it, as a model switch does.
const live = vi.hoisted(() => ({
    facts: null as ModelFacts | null,
    provider: "claude" as string | null,
    /** A signal accessor to read instead, for a test that changes the row under a mounted icon. */
    readFacts: null as null | (() => ModelFacts | null),
    readProvider: null as null | (() => string | null),
    /** The pane meta a node's block has, when a test gives it one. */
    readMeta: null as null | (() => Record<string, unknown> | null),
}));
// The block a local node's blockId names; a test sets readMeta to give the node a pane's meta (and follow it).
vi.mock("@/app/store/global", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: () => () => (live.readMeta ? { meta: live.readMeta() } : null),
    },
}));
vi.mock("@/app/view/agent/icon-facts", () => ({
    effectiveModelFacts: () => (live.readFacts ? live.readFacts() : live.facts),
    effectiveProvider: () => (live.readProvider ? live.readProvider() : live.provider),
    runtimeModelFacts: () => null,
    effectiveAgentRuntime: () => null,
}));

import { AtlasAgentIcon, MIN_BADGE_SCALE } from "./atlas-agent-icon";

afterEach(() => {
    cleanup();
    live.facts = null;
    live.provider = "claude";
    live.readFacts = null;
    live.readProvider = null;
    live.readMeta = null;
});

const agent = (over: Partial<AtlasAgent> = {}): AtlasAgent => ({
    key: "local/Ann",
    name: "Ann",
    provider: "claude",
    state: "working",
    line: null,
    machine: "local",
    agentId: "id-ann",
    seat: null,
    contextTokens: null,
    currentTool: null,
    blockId: null,
    runtimeId: null,
    remote: false,
    stale: false,
    ...over,
});

const badgeTitle = (el: HTMLElement) => el.querySelector(".dual-provider-logo-badge svg title")?.textContent;

describe("AtlasAgentIcon", () => {
    it("draws the harness with the live model's maker as the badge, and follows a model switch", async () => {
        const [facts, setFacts] = createSignal<ModelFacts>({
            id: "deepseek/deepseek-v4.1-flash-1017",
            label: "DeepSeek V4.1 Flash",
            source: "route",
        });
        live.readFacts = facts;
        const { container } = render(() => <AtlasAgentIcon agent={agent()} />);
        expect(badgeTitle(container)).toBe("DeepSeek");
        setFacts({ id: "moonshotai/kimi-k3", label: "Kimi K3", source: "route" });
        await Promise.resolve();
        expect(badgeTitle(container)).toBe("MoonshotAI");
    });

    it("follows a harness move with no reload", async () => {
        const [harness, setHarness] = createSignal("claude");
        live.readProvider = harness;
        live.readMeta = () => ({ agentProvider: "claude" });
        const { container } = render(() => <AtlasAgentIcon agent={agent({ blockId: "b1", provider: "claude" })} />);
        const artwork = () => container.querySelector(".dual-provider-logo > .provider-logo")!.innerHTML;
        const before = artwork();
        setHarness("codex");
        await Promise.resolve();
        expect(artwork()).not.toBe(before);
    });

    it(`drops the badge under the shared scale (${MIN_BADGE_SCALE}) and keeps the harness`, async () => {
        live.facts = { id: "deepseek/deepseek-v4.1-flash-1017", label: "DeepSeek V4.1 Flash", source: "route" };
        const [scale, setScale] = createSignal(MIN_BADGE_SCALE - 0.01);
        const { container } = render(() => <AtlasAgentIcon agent={agent()} scale={scale()} />);
        expect(container.querySelector(".dual-provider-logo")).not.toBeNull();
        expect(container.querySelector(".dual-provider-logo-badge")).toBeNull();
        setScale(MIN_BADGE_SCALE);
        await Promise.resolve();
        expect(badgeTitle(container)).toBe("DeepSeek");
    });

    it("an agent of another machine shows its provider's maker, the Swarm row's pair", () => {
        live.provider = null;
        const { container } = render(() => <AtlasAgentIcon agent={agent({ remote: true, provider: "codex" })} />);
        expect(container.querySelector(".dual-provider-logo > .provider-logo")).not.toBeNull();
        expect(badgeTitle(container)).toBe("OpenAI");
    });

    it("draws a muted ring when no harness is known, so the name keeps its place", () => {
        live.provider = null;
        const { container } = render(() => <AtlasAgentIcon agent={agent({ remote: true, provider: null })} />);
        const unknown = container.querySelector(".atlas-node__icon--unknown") as HTMLElement;
        expect(unknown).not.toBeNull();
        expect(unknown.style.width).toBe("16px");
        expect(unknown.getAttribute("aria-label")).toBeTruthy();
        expect(container.querySelector(".dual-provider-logo")).toBeNull();
    });

    it("sizes the harness as asked", () => {
        const { container } = render(() => <AtlasAgentIcon agent={agent()} size={14} />);
        const pair = container.querySelector(".dual-provider-logo") as HTMLElement;
        expect(pair.style.width).toBe("14px");
    });
});
