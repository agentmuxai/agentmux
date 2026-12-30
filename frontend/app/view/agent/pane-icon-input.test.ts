// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import type { AgentDefinition } from "@/app/store/rpc-api";
import type { ModelFacts } from "@/app/agent-model/model-tag";

import { iconInputFor, iconInputForHarness, iconInputForProvider, paneIconInput, samePaneIconInput } from "./pane-icon-input";
import { resolveEffectiveVendor } from "./providers/catalog";

const ROUTED = {
    route: "openrouter",
    route_label: "OpenRouter",
    model: "deepseek/deepseek-v4.1-flash-1017",
    label: "DeepSeek V4.1 Flash",
};

const facts = (over: Partial<ModelFacts>): ModelFacts => ({ provider: "claude", ...over });

const def = (id: string, model_vendor_base_url = "") => ({ id, model_vendor_base_url }) as unknown as AgentDefinition;

describe("paneIconInput", () => {
    it("is null before an agent has launched into the pane", () => {
        expect(paneIconInput(undefined, [])).toBeNull();
        expect(paneIconInput({ agentIcon: "robot" }, [])).toBeNull();
    });

    it("shows the harness with the model answering on a route", () => {
        expect(paneIconInput({ agentProvider: "claude", "agent:route_model": ROUTED }, [])).toEqual({
            harness: "claude",
            vendor: "deepseek",
            modelText: "DeepSeek V4.1 Flash via OpenRouter",
        });
    });

    it("follows the model switched in place while the harness stays", () => {
        const before = paneIconInput({ agentProvider: "claude", "agent:route_model": ROUTED }, []);
        const after = paneIconInput(
            {
                agentProvider: "claude",
                "agent:route_model": { ...ROUTED, model: "moonshotai/kimi-k3", label: "Kimi K3" },
            },
            []
        );
        expect(after?.harness).toBe(before?.harness);
        expect(after?.vendor).toBe("moonshot");
        expect(samePaneIconInput(before, after)).toBe(false);
    });

    it("falls back to the vendor of today off a route (null or absent)", () => {
        const defs = [def("def-1")];
        const absent = paneIconInput({ agentProvider: "claude", agentId: "def-1" }, defs);
        const nulled = paneIconInput({ agentProvider: "claude", agentId: "def-1", "agent:route_model": null }, defs);
        expect(absent?.modelText).toBeUndefined();
        expect(nulled).toEqual(absent);
        expect(absent?.vendor).toBe("anthropic");
    });

    it("is a custom endpoint when the definition has a vendor base URL", () => {
        const defs = [def("def-2", "http://localhost:1234")];
        expect(paneIconInput({ agentProvider: "claude", agentId: "def-2" }, defs)?.vendor).toBe("custom");
    });

    it("is a custom endpoint when the pane's environment points at a server of its own, with no definition at hand", () => {
        const on = (url: string) => ({ agentProvider: "claude", "cmd:env": { ANTHROPIC_BASE_URL: url } });
        expect(paneIconInput(on("http://localhost:11434"), [])?.vendor).toBe("custom");
        // What a reply says it came from does not make the maker the one it talks to.
        const reply = facts({ id: "claude-sonnet-5-6", label: "Sonnet 5.6", source: "observed" });
        expect(paneIconInput(on("http://localhost:11434"), [], reply)?.vendor).toBe("custom");
        expect(iconInputFor(on("http://localhost:11434"), "claude", reply)?.vendor).toBe("custom");
        expect(paneIconInput(on("https://api.anthropic.com"), [], reply)?.vendor).toBe("anthropic");
        // The name is read in any letter case, as the launch reads it.
        const lower = { agentProvider: "claude", "cmd:env": { anthropic_base_url: "http://localhost:11434" } };
        expect(paneIconInput(lower, [], reply)?.vendor).toBe("custom");
        // A route's gateway is not the agent's own server: the route's model keeps its maker's mark.
        const routed = { ...on("http://127.0.0.1:4000"), "agent:route_model": ROUTED };
        expect(paneIconInput(routed, [])?.vendor).toBe("deepseek");
    });

    it("resolves a provider alias, and a quick launch agent id as the provider", () => {
        expect(paneIconInput({ agentProvider: "codex-cli" }, [])?.harness).toBe("codex");
        expect(paneIconInput({ agentId: "codex" }, [])?.harness).toBe("codex");
    });

    it("follows a harness change the runtime reports (a move), with no meta rewrite", () => {
        expect(paneIconInput({ agentProvider: "claude" }, [], null, "agy")?.harness).toBe("agy");
        expect(paneIconInput({ agentProvider: "claude" }, [], null, "claude")?.harness).toBe("claude");
    });
});

describe("paneIconInput, from the agent's live model facts", () => {
    it("badges the maker of the model the agent runs now, not the harness or a stale pane", () => {
        const meta = { agentProvider: "claude", agentInstanceId: "uid-1" };
        const deepseek = paneIconInput(meta, [], facts({ id: "deepseek/deepseek-v4.1-flash-1017", label: "DeepSeek V4.1 Flash", source: "route" }));
        expect(deepseek).toEqual({ harness: "claude", vendor: "deepseek", modelText: "DeepSeek V4.1 Flash" });
        const kimi = paneIconInput(meta, [], facts({ id: "moonshotai/kimi-k3", label: "Kimi K3", source: "route" }));
        expect(kimi?.vendor).toBe("moonshot");
        expect(samePaneIconInput(deepseek, kimi)).toBe(false);
    });

    it("uses the pane's route words when the facts are that same route model", () => {
        const meta = { agentProvider: "claude", "agent:route_model": ROUTED };
        const shown = paneIconInput(meta, [], facts({ id: ROUTED.model, label: "DeepSeek V4.1 Flash", source: "route" }));
        expect(shown).toEqual({ harness: "claude", vendor: "deepseek", modelText: "DeepSeek V4.1 Flash via OpenRouter" });
    });

    it("draws no badge for a route model whose maker is unknown, and never the harness's", () => {
        const shown = paneIconInput(
            { agentProvider: "claude" },
            [],
            facts({ id: "some-model", label: "Mystery Model", source: "route" })
        );
        expect(shown).toEqual({ harness: "claude", vendor: "", modelText: "Mystery Model" });
    });

    it("does not pair a stale pane route with the live model id", () => {
        const meta = {
            agentProvider: "claude",
            "agent:route_model": { route: "bedrock", model: "anthropic.claude-old", label: "Old" },
        };
        const shown = paneIconInput(meta, [], facts({ id: "deepseek-v4.1", label: "DeepSeek V4.1", source: "route" }));
        expect(shown?.vendor).toBe("deepseek");
    });

    it("recognizes a Bedrock maker id without pane route metadata", () => {
        expect(
            paneIconInput({ agentProvider: "claude" }, [], facts({ id: "anthropic.claude-sonnet-5-5", source: "route" }))?.vendor
        ).toBe("anthropic");
        expect(iconInputForHarness("claude", facts({ id: "amazon.nova-pro", source: "route" }))?.vendor).toBe("amazon");
    });

    it("maps an ACP harness's provider-prefixed model id to the maker", () => {
        // Pi reports "google-vertex/gemini-4-neon" for Zeno: Gemini's mark, not the harness's or a blank badge.
        const shown = paneIconInput(
            { agentProvider: "pi" },
            [],
            facts({ provider: "pi", id: "google-vertex/gemini-4-neon", label: "Gemini 4 Neon", source: "route" })
        );
        expect(shown).toEqual({ harness: "pi", vendor: "gemini", modelText: "Gemini 4 Neon" });
        // With only the label (no id), the same maker is read from the words.
        const labelOnly = paneIconInput(
            { agentProvider: "pi" },
            [],
            facts({ provider: "pi", label: "google-vertex/gemini-4-neon", source: "route" })
        );
        expect(labelOnly?.vendor).toBe("gemini");
    });

    it("badges an Antigravity CLI agent's Gemini model with Gemini's mark, not the Google G", () => {
        // #49876: Ani, on gemini-4-hydrogen, must show the Antigravity harness and the Gemini badge.
        const shown = paneIconInput(
            { agentProvider: "agy" },
            [],
            facts({ provider: "agy", id: "gemini-4-hydrogen", label: "gemini-4-hydrogen", source: "effective" })
        );
        expect(shown).toEqual({ harness: "agy", vendor: "gemini" });
        // A high-effort pick is the same family, and so the same mark.
        expect(
            paneIconInput(
                { agentProvider: "agy" },
                [],
                facts({ provider: "agy", id: "gemini-4-hydrogen-high", source: "effective" })
            )?.vendor
        ).toBe("gemini");
    });

    it("keeps the Antigravity harness when a Gemini CLI agent is moved to agy", () => {
        // The pane's meta still says gemini; the live runtime row says agy. The harness follows the live row, and
        // the model (a Gemini one) keeps the Gemini badge.
        const shown = paneIconInput(
            { agentProvider: "gemini" },
            [],
            facts({ provider: "agy", id: "gemini-4-neon", label: "Gemini 4 Neon", source: "effective" }),
            "agy"
        );
        expect(shown).toEqual({ harness: "agy", vendor: "gemini" });
        expect(iconInputFor({ agentProvider: "gemini" }, "agy", facts({ provider: "agy", id: "gemini-4-neon", source: "effective" }), "agy")).toEqual({
            harness: "agy",
            vendor: "gemini",
        });
    });

    it("draws no badge when the model is unknown", () => {
        expect(paneIconInput({ agentProvider: "claude" }, [], facts({ source: "unknown" }))?.vendor).toBe("");
    });

    it("takes an off-route model's maker from its id, else the harness's own", () => {
        expect(paneIconInput({ agentProvider: "dsh" }, [], facts({ id: "deepseek-v4.1", source: "effective" }))?.vendor).toBe("deepseek");
        expect(paneIconInput({ agentProvider: "claude" }, [], facts({ id: "sonnet", label: "Sonnet 5.5", source: "effective" }))?.vendor).toBe(
            "anthropic"
        );
        expect(paneIconInput({ agentProvider: "claude" }, [], facts({ id: "some-model", source: "effective" }))?.vendor).toBe("anthropic");
    });

    it("keeps a custom endpoint's own badge when the model names no maker", () => {
        const defs = [def("def-1", "http://localhost:1234")];
        const shown = paneIconInput(
            { agentProvider: "claude", agentId: "def-1" },
            defs,
            facts({ id: "sonnet", source: "effective" })
        );
        expect(shown?.vendor).toBe("custom");
    });

    it("keeps the pane's route while a switch is only requested", () => {
        const meta = { agentProvider: "claude", "agent:route_model": ROUTED };
        const shown = paneIconInput(meta, [], facts({ id: "moonshotai/kimi-k3", source: "requested" }));
        expect(shown).toEqual({ harness: "claude", vendor: "deepseek", modelText: "DeepSeek V4.1 Flash via OpenRouter" });
    });
});

describe("a harness with no model reported yet", () => {
    it("badges an agy agent Gemini, not the Google G", () => {
        // An agy agent only runs Gemini models, so a stopped or never-launched one badges Gemini until a model is reported.
        expect(iconInputForHarness("agy")).toEqual({ harness: "agy", vendor: "gemini" });
        expect(iconInputForProvider("agy")).toEqual({ harness: "agy", vendor: "gemini" });
        expect(iconInputForProvider("agy-cli")).toEqual({ harness: "agy", vendor: "gemini" });
        expect(iconInputFor(undefined, "agy")).toEqual({ harness: "agy", vendor: "gemini" });
        // The pane's agent id names the harness too (a quick launch, no provider string).
        expect(paneIconInput({ agentId: "agy" }, [])).toEqual({ harness: "agy", vendor: "gemini" });
    });

    it("leaves the catalog's company vendor alone", () => {
        // "google" is the company, used for service selection and the account brand; only the badge prefers Gemini's mark.
        expect(resolveEffectiveVendor("agy", undefined)).toBe("google");
        expect(iconInputForProvider("claude")?.vendor).toBe("anthropic");
    });

    it("keeps a custom endpoint as its own badge", () => {
        expect(iconInputForHarness("agy", undefined, "http://localhost:1234")?.vendor).toBe("custom");
    });

    it("badges Gemini for an agy model id that names no maker", () => {
        expect(iconInputForHarness("agy", facts({ provider: "agy", id: "some-model", source: "effective" }))?.vendor).toBe("gemini");
    });
});

describe("samePaneIconInput", () => {
    it("compares by value, so a meta write that changes nothing builds no new icon", () => {
        const a = paneIconInput({ agentProvider: "claude", "agent:route_model": ROUTED }, []);
        const b = paneIconInput({ agentProvider: "claude", "agent:route_model": { ...ROUTED }, other: 1 }, []);
        expect(samePaneIconInput(a, b)).toBe(true);
        expect(samePaneIconInput(a, null)).toBe(false);
        expect(samePaneIconInput(null, null)).toBe(true);
    });
});

describe("iconInputFor", () => {
    it("is the pane's own input when the pane has launched an agent, route and all", () => {
        const meta = { agentProvider: "claude", "agent:route_model": ROUTED };
        expect(iconInputFor(meta, "claude")).toEqual(paneIconInput(meta, []));
        expect(iconInputFor(meta, undefined)?.vendor).toBe("deepseek");
    });

    it("takes the runtime's model for a row with only a provider string", () => {
        const shown = iconInputFor(undefined, "claude", facts({ id: "deepseek/deepseek-v4.1-flash-1017", label: "DeepSeek V4.1 Flash", source: "route" }));
        expect(shown).toEqual({ harness: "claude", vendor: "deepseek", modelText: "DeepSeek V4.1 Flash" });
    });

    it("is the harness with its usual maker when only a provider is known", () => {
        expect(iconInputFor(undefined, "claude")).toEqual({ harness: "claude", vendor: "anthropic" });
        expect(iconInputFor({ agentIcon: "robot" }, "codex")).toEqual({ harness: "codex", vendor: "openai" });
    });

    it("resolves an alias as a pane does", () => {
        expect(iconInputFor(undefined, "claude-code")).toEqual(iconInputFor({ agentProvider: "claude-code" }, undefined));
    });

    it("is null when nothing is known, never a guess", () => {
        for (const provider of [undefined, null, "", "  "]) expect(iconInputFor(undefined, provider)).toBeNull();
        expect(iconInputFor({ agentIcon: "robot" }, null)).toBeNull();
    });

    it("reads a provider-only row (My Agents) with its runtime facts", () => {
        expect(iconInputForProvider("claude", facts({ id: "deepseek-v4.1", source: "route" }))?.vendor).toBe("deepseek");
        expect(iconInputForProvider("claude")?.vendor).toBe("anthropic");
        expect(iconInputForProvider("", facts({ id: "deepseek-v4.1" }))).toBeNull();
    });
});
