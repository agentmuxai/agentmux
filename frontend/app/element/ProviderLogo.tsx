// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Brand icons sourced from @lobehub/icons-static-svg (MIT) and two
// vendor images (Plandex's PNG, Pi's SVG). The lobehub SVGs use
// width="1em"/height="1em", so the wrapping span's font-size drives the
// rendered pixel size. Mono icons inherit
// fill="currentColor" — set `color` on the wrapper to flip them with
// the theme.

import claudeColorSvg from "@lobehub/icons-static-svg/icons/claude-color.svg?raw";
import anthropicSvg from "@lobehub/icons-static-svg/icons/anthropic.svg?raw";
import codexColorSvg from "@lobehub/icons-static-svg/icons/codex-color.svg?raw";
import geminiColorSvg from "@lobehub/icons-static-svg/icons/gemini-color.svg?raw";
import copilotColorSvg from "@lobehub/icons-static-svg/icons/copilot-color.svg?raw";
import openaiSvg from "@lobehub/icons-static-svg/icons/openai.svg?raw";
import moonshotSvg from "@lobehub/icons-static-svg/icons/moonshot.svg?raw";
import githubSvg from "@lobehub/icons-static-svg/icons/github.svg?raw";
import awsSvg from "@lobehub/icons-static-svg/icons/aws-color.svg?raw";
import opencodeSvg from "@lobehub/icons-static-svg/icons/opencode.svg?raw";
import grokSvg from "@lobehub/icons-static-svg/icons/grok.svg?raw";
import hermesSvg from "@lobehub/icons-static-svg/icons/hermesagent.svg?raw";
import antigravitySvg from "@lobehub/icons-static-svg/icons/antigravity-color.svg?raw";
import deepseekColorSvg from "@lobehub/icons-static-svg/icons/deepseek-color.svg?raw";
import qwenColorSvg from "@lobehub/icons-static-svg/icons/qwen-color.svg?raw";
import zhipuColorSvg from "@lobehub/icons-static-svg/icons/zhipu-color.svg?raw";
import mistralColorSvg from "@lobehub/icons-static-svg/icons/mistral-color.svg?raw";
import nvidiaColorSvg from "@lobehub/icons-static-svg/icons/nvidia-color.svg?raw";
import cohereColorSvg from "@lobehub/icons-static-svg/icons/cohere-color.svg?raw";
import ai21ColorSvg from "@lobehub/icons-static-svg/icons/ai21-brand-color.svg?raw";
import perplexityColorSvg from "@lobehub/icons-static-svg/icons/perplexity-color.svg?raw";
import qwenSvg from "@lobehub/icons-static-svg/icons/qwen.svg?raw";
import zhipuSvg from "@lobehub/icons-static-svg/icons/zhipu.svg?raw";
import openrouterColorSvg from "@lobehub/icons-static-svg/icons/openrouter-color.svg?raw";
import bedrockColorSvg from "@lobehub/icons-static-svg/icons/bedrock-color.svg?raw";
import xaiSvg from "@lobehub/icons-static-svg/icons/xai.svg?raw";
import ollamaSvg from "@lobehub/icons-static-svg/icons/ollama.svg?raw";
import metaColorSvg from "@lobehub/icons-static-svg/icons/meta-color.svg?raw";
// Muse's own mark, the script-style "M" of Meta's Muse model, from @lobehub/icons-static-svg 1.107.0 (MIT):
// icons/muse-color.svg, copied here because the installed package is older and has no Muse icon. The Muse Code
// harness has no logo of its own and uses the model's.
import museColorSvg from "@/app/element/icons/muse-color.svg?raw";
import plandexUrl from "@/app/element/icons/plandex.png?url";
import piUrl from "@/app/element/icons/pi.svg?url";
import agentmuxIconUrl from "@/app/asset/agentmux-icon.png?url";
import type { JSX } from "solid-js";
import { uniquifySvgIds } from "@/util/svg-ids";

// Inlined SVGs need unique ids per copy: see uniquifySvgIds (@/util/svg-ids).

// Company marks: DeepSeek's (also the mark of its harness) and the makers of the models a route serves, which the
// pane header's model badge shows.
// Model vendors a route can resolve to (an agent on a route answers
// as "openrouter", not the maker). The mono marks (xAI, Ollama) inherit the
// theme's text color.
const MAKER_MARKS = new Map<string, string>([
    ["dsh", deepseekColorSvg],
    ["deepseek", deepseekColorSvg],
    ["qwen", qwenColorSvg],
    ["zhipu", zhipuColorSvg],
    ["mistral", mistralColorSvg],
    ["nvidia", nvidiaColorSvg],
    ["cohere", cohereColorSvg],
    ["ai21", ai21ColorSvg],
    ["perplexity", perplexityColorSvg],
    ["amazon", awsSvg],
    ["openrouter", openrouterColorSvg],
    ["bedrock", bedrockColorSvg],
    ["xai", xaiSvg],
    ["ollama", ollamaSvg],
    ["meta", metaColorSvg],
    // The Muse Code harness (id "muse"): the Muse model's mark, not Meta's, which stays the vendor in DualProviderLogo.
    ["muse", museColorSvg],
    // The Hermes Agent harness (Nous Research).
    ["hermes", hermesSvg],
    // The Antigravity CLI harness (Google): Google's own Antigravity mark, not Gemini's. Source:
    // @lobehub/icons-static-svg's antigravity-color.svg (MIT), the set every harness mark here comes from; Simple Icons
    // has no Antigravity entry, and Google publishes the mark on https://antigravity.google/press/. The retired earlier
    // Antigravity integration was the same product, so its kept rows wear the same mark instead of a letter.
    ["agy", antigravitySvg],
    ["antigravity", antigravitySvg],
    ["antigravity_cli", antigravitySvg],
]);

// At badge size (8-10 px) a dark colour mark is a blob on the dark theme: the
// mono variant, drawn in the theme's text colour, is what stays legible.
const SMALL_MONO: Record<string, string> = { qwen: qwenSvg, zhipu: zhipuSvg };

/** The mark for `p`, mono at badge size where the colour one would not read. */
const markFor = (p: string, small: boolean): string | undefined => (small ? SMALL_MONO[p] : undefined) ?? MAKER_MARKS.get(p);

interface ProviderLogoProps {
    provider: string;
    size?: number;
    class?: string;
}

// Every wrapper carries the size asked for, the letter mark's too: a container that sizes a logo's svg in `em` (the tab's
// badge) then gets that size, not its own.
export const ProviderLogo = (props: ProviderLogoProps): JSX.Element => {
    const size = () => props.size ?? 24;

    const inner = (): { html?: string; png?: string; jsx?: JSX.Element } => {
        const p = (props.provider ?? "").toLowerCase();

        // Distinct icons on purpose: "claude" is the harness (Claude Code,
        // the CLI), "anthropic" is the model vendor serving responses. Using
        // the same icon for both would defeat the point of DualProviderLogo,
        // which exists specifically to show harness and vendor as separate
        // things.
        if (p === "claude") return { html: claudeColorSvg };
        if (p === "anthropic") return { html: anthropicSvg };
        if (p === "codex") return { html: codexColorSvg };
        if (p === "openai") return { html: openaiSvg };
        if (p === "gemini") return { html: geminiColorSvg };
        if (p === "github") return { html: githubSvg };
        if (p === "copilot" || p === "githubcopilot" || p === "github-copilot") return { html: copilotColorSvg };
        if (p === "moonshot") return { html: moonshotSvg };
        if (p === "aws") return { html: awsSvg };
        if (p === "opencode") return { html: opencodeSvg };
        if (p === "grok") return { html: grokSvg };
        const mark = markFor(p, (props.size ?? 24) <= 12);
        if (mark) return { html: mark };
        // Plandex only: Pi (pi-coding-agent) is a different project, and
        // showing Plandex's mark on it named the wrong product.
        if (p === "plandex") return { png: plandexUrl };
        // Pi's own mark, the three-colour logo from https://pi.dev/logo.svg
        // (MIT, earendil-works/pi). It has no width/height, so it renders as
        // an <img> at the requested size, like Plandex's PNG.
        if (p === "pi") return { png: piUrl };
        // AgentMux's own brand mark — the app's block-tile icon (same mark as
        // the taskbar/favicon icon, assets/linux/icons/hicolor/*/apps/agentmux.png).
        if (p === "agentmux") return { png: agentmuxIconUrl };

        // Handcrafted multi-color Slack mark (the package ships only a mono
        // variant; the brand is recognized by its four colors).
        if (p === "slack") {
            return {
                jsx: (
                    <svg width={size()} height={size()} viewBox="0 0 24 24" aria-hidden="true">
                        <path d="M5.04 15.16a2.52 2.52 0 1 1-2.52-2.52h2.52v2.52z" fill="#E01E5A" />
                        <path d="M6.31 15.16a2.52 2.52 0 0 1 5.04 0v6.32a2.52 2.52 0 0 1-5.04 0v-6.32z" fill="#E01E5A" />
                        <path d="M8.83 5.04a2.52 2.52 0 1 1 2.52-2.52v2.52H8.83z" fill="#36C5F0" />
                        <path d="M8.83 6.31a2.52 2.52 0 0 1 0 5.04H2.52a2.52 2.52 0 0 1 0-5.04h6.31z" fill="#36C5F0" />
                        <path d="M18.96 8.83a2.52 2.52 0 1 1 2.52 2.52h-2.52V8.83z" fill="#2EB67D" />
                        <path d="M17.69 8.83a2.52 2.52 0 0 1-5.04 0V2.52a2.52 2.52 0 0 1 5.04 0v6.31z" fill="#2EB67D" />
                        <path d="M15.17 18.96a2.52 2.52 0 1 1-2.52 2.52v-2.52h2.52z" fill="#ECB22E" />
                        <path d="M15.17 17.69a2.52 2.52 0 0 1 0-5.04h6.31a2.52 2.52 0 0 1 0 5.04h-6.31z" fill="#ECB22E" />
                    </svg>
                ),
            };
        }

        // Handcrafted multi-color Google G (more recognizable than
        // simple-icons' monochrome G).
        if (p === "google") {
            return {
                jsx: (
                    <svg width={size()} height={size()} viewBox="0 0 24 24" aria-hidden="true">
                        <path d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92c-.26 1.37-1.04 2.53-2.21 3.31v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.09z" fill="#4285F4" />
                        <path d="M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84C3.99 20.53 7.7 23 12 23z" fill="#34A853" />
                        <path d="M5.84 14.09c-.22-.66-.35-1.36-.35-2.09s.13-1.43.35-2.09V7.07H2.18C1.43 8.55 1 10.22 1 12s.43 3.45 1.18 4.93l2.85-2.22.81-.62z" fill="#FBBC05" />
                        <path d="M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.07l3.66 2.84c.87-2.6 3.3-4.53 6.16-4.53z" fill="#EA4335" />
                    </svg>
                ),
            };
        }

        // Default: first letter of provider name in a circle.
        const letter = (props.provider ?? "?").charAt(0).toUpperCase();
        return {
            jsx: (
                <svg width={size()} height={size()} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                    <text x="12" y="17" text-anchor="middle" font-size="14" font-family="system-ui, sans-serif" font-weight="600">
                        {letter}
                    </text>
                </svg>
            ),
        };
    };

    const cls = `provider-logo${props.class ? ` ${props.class}` : ""}`;
    const r = inner();

    if (r.png) {
        return <img src={r.png} alt="" aria-hidden="true" class={cls} width={size()} height={size()} />;
    }

    if (r.html) {
        // SolidJS innerHTML mounts the raw SVG. font-size drives the
        // 1em-based sizing inside lobehub's SVGs. uniquifySvgIds prevents
        // gradient/id collisions when the same icon mounts more than once
        // on one page (see @/util/svg-ids).
        return (
            <span
                class={cls}
                style={{ "font-size": `${size()}px`, "line-height": 0, display: "inline-flex" }}
                aria-hidden="true"
                innerHTML={uniquifySvgIds(r.html)}
            />
        );
    }

    return (
        <span class={cls} style={{ "font-size": `${size()}px` }} aria-hidden="true">
            {r.jsx}
        </span>
    );
};

ProviderLogo.displayName = "ProviderLogo";
