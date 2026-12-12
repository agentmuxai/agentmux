// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { remoteProviderUnknown, SwarmProviderIcon } from "./swarm-provider-icon";

afterEach(cleanup);

// REPORT_SWARM_REMOTE_PROVIDER_ICON_RCA_2026_10_18.md §6.2.
describe("SwarmProviderIcon", () => {
    it("draws the provider's logo when one is known", () => {
        const { container } = render(() => <SwarmProviderIcon provider="claude" unknownTitle="x" />);
        expect(container.querySelector(".provider-logo")).not.toBeNull();
        expect(container.querySelector(".swarm-provider-unknown")).toBeNull();
    });

    it("draws a neutral mark, never the AgentMux logo, when none is known", () => {
        for (const provider of [undefined, null, "", "  "]) {
            const { container } = render(() => (
                <SwarmProviderIcon provider={provider} unknownTitle={remoteProviderUnknown()} />
            ));
            const mark = container.querySelector(".swarm-provider-unknown")!;
            expect(mark).not.toBeNull();
            expect(mark.getAttribute("data-hover-tip")).toBe(remoteProviderUnknown());
            expect(container.querySelector(".provider-logo")).toBeNull();
            expect(container.querySelector("img")).toBeNull();
            cleanup();
        }
    });
});

const ROUTED = {
    route: "openrouter",
    route_label: "OpenRouter",
    model: "deepseek/deepseek-v4.1-flash-1017",
    label: "DeepSeek V4.1 Flash",
};

describe("SwarmProviderIcon, the harness with the model's maker", () => {
    it("draws no badge when the harness is its own maker", () => {
        const { container } = render(() => <SwarmProviderIcon provider="goose" meta={{ agentProvider: "goose" }} unknownTitle="x" />);
        expect(container.querySelector(".dual-provider-logo")).not.toBeNull();
        expect(container.querySelector(".dual-provider-logo-badge")).toBeNull();
    });

    it("draws the badge of the harness's usual maker with no route, and from a provider string alone", () => {
        for (const meta of [{ agentProvider: "claude" }, undefined]) {
            const { container } = render(() => <SwarmProviderIcon provider="claude" meta={meta} unknownTitle="x" />);
            expect(container.querySelector(".dual-provider-logo-badge")).not.toBeNull();
            expect(container.querySelector(".dual-provider-logo")!.getAttribute("aria-label")).toBe(
                "Claude Code harness running on Anthropic"
            );
            cleanup();
        }
    });

    it("names a route model and its maker in the tooltip, as the tab does", () => {
        const meta = { agentProvider: "claude", "agent:route_model": ROUTED };
        const { container } = render(() => <SwarmProviderIcon provider="claude" meta={meta} unknownTitle="x" />);
        expect(container.querySelector(".dual-provider-logo")!.getAttribute("aria-label")).toBe(
            "Claude Code harness running on DeepSeek V4.1 Flash via OpenRouter"
        );
    });

    it("draws an Antigravity CLI agent's Gemini model with Gemini's mark, never a letter", () => {
        const meta = {
            agentProvider: "agy",
            "agent:route_model": { route: "google-vertex", route_label: "Vertex", model: "gemini-4-neon", label: "Gemini 4 Neon" },
        };
        const { container } = render(() => <SwarmProviderIcon provider="agy" meta={meta} unknownTitle="x" />);
        const harness = container.querySelector(".dual-provider-logo > .provider-logo") as HTMLElement;
        const badge = container.querySelector(".dual-provider-logo-badge .provider-logo") as HTMLElement;
        expect(harness.querySelector("svg title")?.textContent).toBe("Antigravity");
        expect(badge.querySelector("svg title")?.textContent).toBe("Gemini");
        expect(container.querySelector("text")).toBeNull();
    });

    it("builds no new icon for a meta write that changes neither harness nor vendor, and a new one for a switched model", () => {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ agentProvider: "claude", "agent:route_model": ROUTED });
        const { container } = render(() => <SwarmProviderIcon provider="claude" meta={meta()} unknownTitle="x" />);
        const icon = container.querySelector(".dual-provider-logo");
        setMeta({ agentProvider: "claude", "agent:route_model": ROUTED, agentStatus: "working" });
        expect(container.querySelector(".dual-provider-logo")).toBe(icon);
        setMeta({ agentProvider: "claude", "agent:route_model": { ...ROUTED, model: "moonshotai/kimi-k3", label: "Kimi K3" } });
        expect(container.querySelector(".dual-provider-logo")!.getAttribute("aria-label")).toContain("Kimi K3");
    });
});
