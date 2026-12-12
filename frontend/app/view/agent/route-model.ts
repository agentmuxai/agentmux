// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The model an agent really runs, as srv records it on the pane: block meta `agent:route_model`
 * (`crates/srv-core/src/backend/model_gateway/launch.rs`). Absent or null on the harness's own sign-in, where the harness's
 * model is what answers. The pane header reads it for its model badge; the composer footer reads the same field.
 *
 * The badge is the maker of the model, never the route or the harness: a Claude Code pane moved to
 * `deepseek/deepseek-v4.1-flash-1017` on OpenRouter badges DeepSeek, and a Bedrock `anthropic.claude-…` badges Anthropic,
 * not Amazon Bedrock.
 */

/** Block meta key srv writes the route and model under. */
export const ROUTE_MODEL_META_KEY = "agent:route_model";

export interface RouteModel {
    /** The route's id ("openrouter"). */
    route: string;
    routeLabel: string;
    /** The model's id on the route ("deepseek/deepseek-v4.1-flash-1017"). */
    model: string;
    /** The model's name for a person ("DeepSeek V4.1 Flash"). */
    label: string;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/** The pane's route model, or null off a route (absent, null, or not the shape srv writes). */
export function readRouteModel(meta: Record<string, unknown> | null | undefined): RouteModel | null {
    const raw = meta?.[ROUTE_MODEL_META_KEY];
    if (raw == null || typeof raw !== "object") return null;
    const r = raw as Record<string, unknown>;
    const model = str(r.model);
    if (!model) return null;
    const route = str(r.route);
    return { route, routeLabel: str(r.route_label) || route, model, label: str(r.label) || model };
}

/** Model-id maker names whose mark ProviderLogo knows under another id. */
const MAKER_LOGO: Record<string, string> = {
    moonshotai: "moonshot",
    "moonshot-ai": "moonshot",
    "z-ai": "zhipu",
    "x-ai": "xai",
    "meta-llama": "meta",
    mistralai: "mistral",
    "ai21-labs": "ai21",
    "amazon-aws": "amazon",
    "google-vertex": "google",
    "google-vertex-ai": "google",
    vertex: "google",
    vertexai: "google",
    "azure-openai": "openai",
};

/** The makers whose id is also the mark's id. */
const MAKERS: ReadonlySet<string> = new Set([
    "anthropic",
    "openai",
    "google",
    "gemini",
    "deepseek",
    "xai",
    "meta",
    "mistral",
    "nvidia",
    "qwen",
    "moonshot",
    "zhipu",
    "cohere",
    "ai21",
    "amazon",
    "perplexity",
]);

/** A gateway or hosting prefix in an ACP model id: skip it and name the model's maker from what follows. */
const GATEWAYS: ReadonlySet<string> = new Set([
    "openrouter",
    "google-vertex",
    "google-vertex-ai",
    "vertex",
    "vertexai",
    "bedrock",
    "azure",
    "azure-openai",
    "aws",
    "amazon-bedrock",
    "together",
    "groq",
    "fireworks",
    "deepinfra",
    "replicate",
    "ollama",
    "lmstudio",
    "litellm",
    "openai-compatible",
    "anthropic-vertex",
]);

/**
 * A model id with no maker in it, matched on its own maker prefix (`claude-sonnet-5-5` is Anthropic, `gpt-6` OpenAI,
 * `kimi-k3` Moonshot, `sonnet`/`gemini 4 neon` the family's maker). Ordered so a longer name wins before a shorter one.
 * Gemini ids resolve to the Gemini mark (`gemini`), not the Google G: the badge names the family that answers.
 */
const MAKER_PREFIX: readonly [RegExp, string][] = [
    [/^claude(?:-|$)/, "anthropic"],
    [/^(?:sonnet|opus|haiku|fable)(?:-|$)/, "anthropic"],
    [/^(?:gpt|codex|chatgpt|o[1-9])(?:-|$)/, "openai"],
    // Gemini's own mark for a Gemini model, not the Google G: the badge names the family that answers (Neon and
    // Hydrogen included; Google publishes no separate mark for either).
    [/^gemini(?:-|$)/, "gemini"],
    [/^deepseek(?:-|$)/, "deepseek"],
    [/^grok(?:-|$)/, "xai"],
    [/^llama(?:-|$)/, "meta"],
    [/^(?:mistral|mixtral|codestral|devstral|pixtral)(?:-|$)/, "mistral"],
    [/^(?:nemotron|nvidia)(?:-|$)/, "nvidia"],
    [/^qwen(?:[0-9.-]|$)/, "qwen"],
    [/^(?:kimi|moonshot)(?:-|$)/, "moonshot"],
    [/^glm(?:-|$)/, "zhipu"],
    [/^(?:command|cohere)(?:-|$)/, "cohere"],
    [/^jamba(?:-|$)/, "ai21"],
    [/^(?:nova|titan)(?:-|$)/, "amazon"],
    [/^sonar(?:-|$)/, "perplexity"],
];

function makerFromPrefix(text: string): string | null {
    for (const [prefix, maker] of MAKER_PREFIX) if (prefix.test(text)) return maker;
    return null;
}

/** A segment that is a maker's own id or alias, never a gateway. */
function makerFromSegment(segment: string): string | null {
    const alias = MAKER_LOGO[segment];
    if (alias) return alias;
    return MAKERS.has(segment) ? segment : null;
}

/** A segment whose maker sits before a dot (`anthropic.claude-…`, `amazon.nova-…`), when the part before it is a known maker. */
function makerFromDotted(text: string): string | null {
    const dot = text.indexOf(".");
    if (dot <= 0) return null;
    return makerFromSegment(text.slice(0, dot));
}

/**
 * The logo id of the maker of a model id: a maker named in a provider-prefixed id (`google-vertex/gemini-4-neon` is
 * Google), a maker before a dot (`anthropic.claude-…`), the part before the slash (`deepseek/…` is DeepSeek), or a
 * known maker prefix on a bare id (`claude-sonnet-5-5`, `deepseek-v4.1`). Null when nothing names a maker: the caller
 * draws a neutral mark, never the route's or the harness's mark in its place.
 */
export function makerLogoForModelId(modelId: string | null | undefined, _route?: string | null): string | null {
    const id = str(modelId)
        .trim()
        .toLowerCase()
        .replace(/\s+/g, "-");
    if (!id) return null;
    const parts = id.split("/").filter(Boolean);
    if (parts.length > 1) {
        // Google is both a maker (`google/…`) and the company whose Gemini family has its own mark: keep looking
        // past it for a model family, so `google/gemini-4-neon` and `openrouter/google/gemini-4-neon` badge Gemini,
        // while a Google model with no family of its own (`google/gemma-3`) still badges the Google G.
        let google = false;
        // A hosting prefix (Vertex, Azure OpenAI) still names a maker when nothing in the model part does:
        // `google-vertex/gemma-3` is a Google model. Remembered only as a last resort.
        let host: string | null = null;
        for (const part of parts) {
            // A hosting prefix names where the model runs, not who makes it: `google-vertex/gemini-4-neon` is a
            // Gemini model (Gemini's mark), and `google-vertex/anthropic.claude-…` an Anthropic one.
            if (GATEWAYS.has(part)) {
                host ??= makerFromSegment(part);
                continue;
            }
            const named = makerFromSegment(part);
            if (named === "google") {
                google = true;
                continue;
            }
            if (named) return named;
            const dotted = makerFromDotted(part);
            if (dotted) return dotted;
            const prefix = makerFromPrefix(part);
            if (prefix) return prefix;
        }
        if (google) return "google";
        if (host) return host;
        const first = parts[0];
        return GATEWAYS.has(first) ? null : (makerFromSegment(first) ?? first);
    }
    const dotted = makerFromDotted(id);
    if (dotted) return dotted;
    return makerFromPrefix(id);
}

/**
 * The logo id of the maker of a route model. A model id that names no maker gives null, never the route's mark:
 * OpenRouter and Bedrock serve other makers' models.
 */
export function modelMakerLogo(model: RouteModel): string | null {
    return makerLogoForModelId(model.model, model.route);
}

/** `DeepSeek V4.1 Flash via OpenRouter`: the model and where it is served from, for a tooltip. */
export function routeModelText(model: RouteModel): string {
    return model.routeLabel ? `${model.label} via ${model.routeLabel}` : model.label;
}
