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
};

/**
 * A model id with no maker in it, matched on its own maker prefix (`claude-sonnet-5-5` is Anthropic, `gpt-6` OpenAI,
 * `kimi-k3` Moonshot). Ordered so a longer name wins before a shorter one.
 */
const MAKER_PREFIX: readonly [RegExp, string][] = [
    [/^claude(?:-|$)/, "anthropic"],
    [/^(?:gpt|codex|chatgpt|o[1-9])(?:-|$)/, "openai"],
    [/^gemini(?:-|$)/, "google"],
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

function makerFromSlash(modelId: string): string | null {
    const slash = modelId.indexOf("/");
    if (slash <= 0) return null;
    const maker = modelId.slice(0, slash);
    return MAKER_LOGO[maker] ?? maker;
}

/**
 * The logo id of the maker of a model id: the part before the slash (`deepseek/…` is DeepSeek), the maker before the
 * dot in a Bedrock id (`anthropic.claude-…`), or a known maker prefix on a bare id (`claude-sonnet-5-5`). Null when
 * nothing names a maker: the caller draws a neutral mark, never the route's or the harness's mark in its place.
 */
export function makerLogoForModelId(modelId: string | null | undefined, route?: string | null): string | null {
    const id = str(modelId).trim().toLowerCase();
    if (!id) return null;
    const slashed = makerFromSlash(id);
    if (slashed) return slashed;
    if (str(route).toLowerCase() === "bedrock") {
        const dot = id.indexOf(".");
        if (dot > 0) {
            const maker = id.slice(0, dot);
            return MAKER_LOGO[maker] ?? maker;
        }
        return null;
    }
    for (const [prefix, maker] of MAKER_PREFIX) if (prefix.test(id)) return maker;
    return null;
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
