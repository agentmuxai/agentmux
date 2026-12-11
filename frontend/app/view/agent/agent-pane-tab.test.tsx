// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({
    MOS: { makeORef: (t: string, id: string) => `${t}:${id}` },
    atoms: { fullConfigAtom: () => ({ widgets: {} }) },
}));
const renameCommand = vi.fn(async (_client: unknown, _args: unknown) => ({}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { RenameAgentDefinitionTitleCommand: (c: unknown, a: unknown) => renameCommand(c, a) } }));
const setBlockMeta = vi.fn(async (_blockId: string, _meta: Record<string, unknown>) => {});
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: (b: string, m: Record<string, unknown>) => setBlockMeta(b, m) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

// The live facts the tab follows, as the runtime store would give them; null by default, so the pane's own meta decides.
const liveFacts = vi.hoisted(() => ({ value: null as null | { id?: string; label?: string; source?: string } }));
vi.mock("./icon-facts", () => ({ effectiveModelFacts: () => liveFacts.value, effectiveProvider: () => null, runtimeModelFacts: () => null }));

import { describePaneTab, PaneTabIconView } from "@/element/pane-tab-model";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { stubPaneTab } from "@/app/block/pane-tab-test-utils";
import { agentPaneTab, agentTabIcon } from "./agent-pane-tab";
import { iconInputFor, paneIconInput } from "./pane-icon-input";
import type { ModelFacts } from "@/app/agent-model/model-tag";

// As in block-registry.ts's agent manifest.
registerPaneTab(stubPaneTab("agent", { label: "Agent", icon: "sparkles", tab: agentPaneTab }));

function describeAgent(meta: Record<string, unknown>) {
    return describePaneTab({ blockId: "b1", view: "agent", meta: { view: "agent", ...meta }, ordinal: 1, liveViewModel: null });
}

afterEach(() => cleanup());

describe("agent pane tab", () => {
    it("shows the provider's brand logo, resolving aliases", () => {
        expect(agentTabIcon({ agentProvider: "claude" })).toEqual({ kind: "provider", provider: "claude", vendor: "anthropic" });
    });

    it("falls back to a quick-launch agentId that names a provider", () => {
        expect(agentTabIcon({ agentId: "claude" })).toEqual({ kind: "provider", provider: "claude", vendor: "anthropic" });
    });

    it("an unlaunched picker tab still has an icon and reads as 'Agent' (PR #3341)", () => {
        const tab = describeAgent({});
        expect(tab.icon).toEqual({ kind: "fa", name: "sparkles" });
        expect(tab.label).toBe("Agent");
        expect(tab.rename).toBeUndefined();
    });

    it("labels a launched agent by name and lets it be renamed", () => {
        const tab = describeAgent({ agentName: "Camper", agentId: "def-1", agentProvider: "claude" });
        expect(tab.label).toBe("Camper");
        expect(tab.icon).toEqual({ kind: "provider", provider: "claude", vendor: "anthropic" });
        expect(tab.rename).toBeTypeOf("function");
    });

    it("a history tab reads as \"<agent>'s History\" and can't rename the shared definition", () => {
        const tab = describeAgent({ agentName: "Camper", agentId: "def-1", "agent:historyTabFor": "b0" });
        expect(tab.label).toBe("Camper's History");
        expect(tab.rename).toBeUndefined();
    });

    it("a history tab with no agent name still says whose kind of pane it is", () => {
        const tab = describeAgent({ "agent:historyTabFor": "b0" });
        expect(tab.label).toBe("Agent's History");
    });

    it("a rename renames the definition and clears an earlier pane title, so the new name shows", async () => {
        const tab = describeAgent({ agentId: "def-1", agentName: "Korp", "frame:title": "old pane title" });
        expect(tab.rename).toBeDefined();
        await tab.rename!("BrowserLeader");
        expect(renameCommand).toHaveBeenCalledWith(expect.anything(), { id: "def-1", title: "BrowserLeader" });
        expect(setBlockMeta).toHaveBeenCalledWith("b1", { agentName: "BrowserLeader", "frame:title": null });
    });

    const asMeta = (m: Record<string, unknown>) => m as MetaType;
    const ROUTED = {
        route: "openrouter",
        route_label: "OpenRouter",
        model: "deepseek/deepseek-v4.1-flash-1017",
        label: "DeepSeek V4.1 Flash",
    };

    it("the Swarm row's icon input agrees with the tab's for every kind of pane", () => {
        const routed = { agentProvider: "claude", "agent:route_model": ROUTED };
        const metas: Record<string, unknown>[] = [
            { agentProvider: "claude" },
            { agentId: "claude" },
            { agentProvider: "codex" },
            { agentProvider: "claude-code" },
            routed,
            { ...routed, "agent:route_model": null },
            { ...routed, "agent:route_model": { ...ROUTED, model: "moonshotai/kimi-k3", label: "Kimi K3" } },
        ];
        for (const meta of metas) {
            const tab = agentTabIcon(asMeta(meta));
            const swarm = iconInputFor(meta, "something-else");
            expect(tab && tab.kind === "provider" ? { harness: tab.provider, vendor: tab.vendor } : null).toEqual(
                swarm ? { harness: swarm.harness, vendor: swarm.vendor } : null
            );
        }
    });

    it("the pill's icon is the harness with the model answering as its badge, and follows a switch", () => {
        const meta = { agentProvider: "claude", "agent:route_model": ROUTED };
        expect(agentTabIcon(meta)).toEqual({ kind: "provider", provider: "claude", vendor: "deepseek" });
        const switched = { ...meta, "agent:route_model": { ...ROUTED, model: "moonshotai/kimi-k3", label: "Kimi K3" } };
        expect(agentTabIcon(switched)).toEqual({ kind: "provider", provider: "claude", vendor: "moonshot" });
        expect(agentTabIcon(asMeta({ ...meta, "agent:route_model": null }))).toEqual({
            kind: "provider",
            provider: "claude",
            vendor: "anthropic",
        });
    });

    it("badges the runtime's model even when the pane's meta has no route, and follows a switch", () => {
        liveFacts.value = { id: "deepseek/deepseek-v4.1-flash-1017", label: "DeepSeek V4.1 Flash", source: "route" };
        expect(agentTabIcon({ agentProvider: "claude" })).toEqual({ kind: "provider", provider: "claude", vendor: "deepseek" });
        expect(describeAgent({ agentProvider: "claude" }).modelLine).toBe("Claude Code harness running on DeepSeek V4.1 Flash");
        liveFacts.value = { id: "moonshotai/kimi-k3", label: "Kimi K3", source: "route" };
        expect(agentTabIcon({ agentProvider: "claude" })).toEqual({ kind: "provider", provider: "claude", vendor: "moonshot" });
        liveFacts.value = null;
    });

    it("redraws the badge when the live model facts change, with no reload", async () => {
        const [facts, setFacts] = createSignal<ModelFacts>({
            id: "deepseek/deepseek-v4.1-flash-1017",
            label: "DeepSeek V4.1 Flash",
            source: "route",
        });
        const { container } = render(() => (
            <PaneTabIconView
                icon={() => {
                    const shown = paneIconInput({ agentProvider: "claude" }, [], facts());
                    return shown ? { kind: "provider", provider: shown.harness, vendor: shown.vendor } : undefined;
                }}
            />
        ));
        const title = () => container.querySelector(".dual-provider-logo-badge svg title")?.textContent;
        expect(title()).toBe("DeepSeek");
        setFacts({ id: "moonshotai/kimi-k3", label: "Kimi K3", source: "route" });
        await Promise.resolve();
        expect(title()).toBe("MoonshotAI");
    });

    it("the pill's tooltip names the harness and the model", () => {
        const routed = describeAgent({ agentProvider: "claude", "agent:route_model": ROUTED });
        expect(routed.modelLine).toBe("Claude Code harness running on DeepSeek V4.1 Flash via OpenRouter");
        // Off a route the pill can't tell what the agent runs on (its definition may name a custom endpoint).
        expect(describeAgent({ agentProvider: "claude" }).modelLine).toBeUndefined();
        expect(describeAgent({}).modelLine).toBeUndefined();
    });

    it("draws the badge on the pill's 14 px icon, and none when the harness answers itself", () => {
        const badged = render(() => <PaneTabIconView icon={() => agentTabIcon(asMeta({ agentProvider: "claude", "agent:route_model": ROUTED }))} />);
        expect(badged.container.querySelector(".dual-provider-logo-badge")).not.toBeNull();
        cleanup();
        const bare = render(() => <PaneTabIconView icon={() => ({ kind: "provider", provider: "codex" })} />);
        expect(bare.container.querySelector(".dual-provider-logo-badge")).toBeNull();
        expect(bare.container.querySelector(".provider-logo")).not.toBeNull();
    });

    it("redraws the pill's badge when the model is switched in place, back to none and again", async () => {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ agentProvider: "claude" });
        const { container } = render(() => <PaneTabIconView icon={() => agentTabIcon(asMeta(meta()))} />);
        const title = () => container.querySelector(".dual-provider-logo-badge svg title")?.textContent;
        expect(title()).toBe("Anthropic");
        setMeta({ agentProvider: "claude", "agent:route_model": ROUTED });
        await Promise.resolve();
        expect(title()).toBe("DeepSeek");
        setMeta({ agentProvider: "claude", "agent:route_model": { ...ROUTED, model: "moonshotai/kimi-k3", label: "Kimi K3" } });
        await Promise.resolve();
        expect(title()).toBe("MoonshotAI");
        setMeta({ agentProvider: "claude", "agent:route_model": null });
        await Promise.resolve();
        expect(title()).toBe("Anthropic");
        // The harness mark stays the one mark throughout.
        expect(container.querySelectorAll(".dual-provider-logo > .provider-logo").length).toBe(1);
    });
});
