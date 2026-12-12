// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { modelMakerLogo, readRouteModel, routeModelText } from "./route-model";

const DEEPSEEK = {
    route: "openrouter",
    route_label: "OpenRouter",
    model: "deepseek/deepseek-v4.1-flash-1017",
    label: "DeepSeek V4.1 Flash",
};

describe("readRouteModel", () => {
    it("reads what srv writes", () => {
        expect(readRouteModel({ "agent:route_model": DEEPSEEK })).toEqual({
            route: "openrouter",
            routeLabel: "OpenRouter",
            model: "deepseek/deepseek-v4.1-flash-1017",
            label: "DeepSeek V4.1 Flash",
        });
    });

    it("is null off a route: absent, null, or not the shape", () => {
        expect(readRouteModel(undefined)).toBeNull();
        expect(readRouteModel({})).toBeNull();
        expect(readRouteModel({ "agent:route_model": null })).toBeNull();
        expect(readRouteModel({ "agent:route_model": "deepseek" })).toBeNull();
        expect(readRouteModel({ "agent:route_model": { route: "openrouter" } })).toBeNull();
    });

    it("names the model by its id when srv sent no label", () => {
        const m = readRouteModel({ "agent:route_model": { route: "openrouter", model: "qwen/qwen3.8-max-0902" } });
        expect(m?.label).toBe("qwen/qwen3.8-max-0902");
        expect(m?.routeLabel).toBe("openrouter");
    });
});

describe("modelMakerLogo", () => {
    const logo = (model: string, route = "openrouter") =>
        modelMakerLogo({ route, routeLabel: route, model, label: model });

    it("is the maker named before the slash", () => {
        expect(logo("deepseek/deepseek-v4-pro-0813")).toBe("deepseek");
        expect(logo("qwen/qwen3.8-max-0902")).toBe("qwen");
    });

    it("maps a maker whose mark is filed under another name", () => {
        expect(logo("moonshotai/kimi-k3")).toBe("moonshot");
        expect(logo("z-ai/glm-5.3")).toBe("zhipu");
        expect(logo("x-ai/grok-4")).toBe("xai");
        expect(logo("meta-llama/llama-4-maverick")).toBe("meta");
        expect(logo("mistralai/mistral-large-3")).toBe("mistral");
    });

    it("is the maker on a bare model id, without a route or a slash", () => {
        expect(logo("claude-sonnet-5-5")).toBe("anthropic");
        expect(logo("gpt-6-astra")).toBe("openai");
        expect(logo("o4-mini")).toBe("openai");
        expect(logo("gemini-3-pro")).toBe("gemini");
        expect(logo("deepseek-v4.1")).toBe("deepseek");
        expect(logo("grok-4.7")).toBe("xai");
        expect(logo("llama-4-maverick")).toBe("meta");
        expect(logo("kimi-k3")).toBe("moonshot");
        expect(logo("glm-5.3")).toBe("zhipu");
        expect(logo("qwen3.8-max")).toBe("qwen");
        expect(logo("nemotron-5")).toBe("nvidia");
        expect(logo("command-r-plus")).toBe("cohere");
        expect(logo("jamba-2")).toBe("ai21");
        expect(logo("nova-pro")).toBe("amazon");
    });

    it("badges a Gemini model with Gemini's mark, the family that answers, not the Google G", () => {
        // Antigravity CLI agents report bare Gemini 4 ids; all the variants keep the one Gemini mark.
        expect(logo("gemini-4-hydrogen")).toBe("gemini");
        expect(logo("gemini-4-hydrogen-high")).toBe("gemini");
        expect(logo("gemini-4-neon")).toBe("gemini");
        expect(logo("Gemini 4 Neon")).toBe("gemini");
    });

    it("names the maker in an ACP harness's provider-prefixed id", () => {
        // The hosting prefix is not the maker: a Vertex-hosted Gemini model is Gemini's, not Google's G.
        expect(logo("google-vertex/gemini-4-neon")).toBe("gemini");
        expect(logo("openrouter/deepseek/deepseek-v4.1")).toBe("deepseek");
        expect(logo("openrouter/gemini-4-neon")).toBe("gemini");
        // Google is the maker's company, the Gemini family is the mark: the family segment wins however the id is
        // written, and a Google model with no family of its own keeps the Google G.
        expect(logo("google/gemini-4-neon")).toBe("gemini");
        expect(logo("openrouter/google/gemini-4-neon")).toBe("gemini");
        expect(logo("google/gemma-3-27b")).toBe("google");
        // A hosting prefix is the maker when the model part names none: Vertex's gemma is Google's, Azure OpenAI's
        // unlisted model OpenAI's.
        expect(logo("google-vertex/gemma-3-27b")).toBe("google");
        expect(logo("azure-openai/some-unlisted-model")).toBe("openai");
        expect(logo("azure-openai/gpt-6")).toBe("openai");
        expect(logo("anthropic/claude-sonnet-5-5")).toBe("anthropic");
        expect(logo("deepseek/deepseek-v4.1")).toBe("deepseek");
        // A label rather than an id: spaces are normalized, then the family names the maker.
        expect(logo("Gemini 4 Neon")).toBe("gemini");
        expect(logo("Sonnet 5.5")).toBe("anthropic");
    });

    it("is null when nothing names a maker: never the route's mark for another maker's model", () => {
        expect(logo("some-model")).toBeNull();
        expect(logo("openrouter/some-model")).toBeNull();
    });

    it("is the maker before the dot in a Bedrock model's id, never Bedrock", () => {
        expect(logo("anthropic.claude-sonnet-5-5", "bedrock")).toBe("anthropic");
        expect(logo("amazon.ergo-1.0", "bedrock")).toBe("amazon");
        expect(logo("some-model", "bedrock")).toBeNull();
    });

    it("recognizes a maker before a dot with no route, and falls back to a prefix on Bedrock", () => {
        expect(logo("anthropic.claude-sonnet-5-5", "openrouter")).toBe("anthropic");
        expect(logo("amazon.nova-pro")).toBe("amazon");
        expect(logo("deepseek-v4.1", "bedrock")).toBe("deepseek");
        expect(logo("some.model", "bedrock")).toBeNull();
    });
});

describe("routeModelText", () => {
    it("says the model and where it is served from", () => {
        const m = readRouteModel({ "agent:route_model": DEEPSEEK })!;
        expect(routeModelText(m)).toBe("DeepSeek V4.1 Flash via OpenRouter");
    });
});
