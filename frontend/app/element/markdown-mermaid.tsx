// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { createEffect, createSignal, on, onCleanup, Show, type Accessor } from "solid-js";
import { themePolarityForSurface, type ThemePolarity } from "./theme-polarity";

const ALWAYS_ACTIVE: Accessor<PaneTabVisibility> = () => "active";

let mermaidInitialized = false;
let mermaidInstance: any = null;
let mermaidRenderCount = 0;

/** Mermaid's own theme for the app's: its "dark" has light labels and arrows that vanish on a light pane, its "default"
 *  has dark ones that vanish on a dark pane. */
export const MERMAID_THEMES: Record<ThemePolarity, string> = { dark: "dark", light: "default" };

let initializedFor: ThemePolarity | null = null;
const initializeMermaid = async (polarity: ThemePolarity) => {
    if (!mermaidInitialized) {
        const mermaid = await import("mermaid");
        mermaidInstance = mermaid.default;
        mermaidInitialized = true;
    }
    // Set again whenever the polarity changed since the last diagram: mermaid keeps one global theme.
    if (initializedFor !== polarity) {
        mermaidInstance.initialize({
            startOnLoad: false,
            theme: MERMAID_THEMES[polarity],
            securityLevel: "strict",
        });
        initializedFor = polarity;
    }
};

/**
 * Mermaid renders into a scratch container it appends to <body> (`#d<id>`, with the diagram's own `#<id>` in it).
 * It takes the container away when the render succeeds, but not when the diagram fails to parse: the error SVG stays
 * in <body>, which is a flex row, so each failed diagram becomes a column beside the app and shrinks it. Called after
 * every render, so success and failure both leave nothing behind. The diagram shown in the pane is a copy of the SVG
 * text, so this never touches it.
 */
export function removeMermaidScratch(id: string, doc: Document = document): void {
    doc.getElementById(`d${id}`)?.remove();
    const stray = doc.getElementById(id);
    if (stray && stray.parentElement === doc.body) stray.remove();
}

const Mermaid = (props: { chart: string; visibility?: Accessor<PaneTabVisibility> }) => {
    const { chart } = props;
    let ref!: HTMLDivElement;
    const [svgContent, setSvgContent] = createSignal<string | null>(null);
    const [error, setError] = createSignal<string | null>(null);

    // A hidden diagram keeps its polarity and re-renders when its pane is shown (§4.5).
    const polarity = themePolarityForSurface(props.visibility ?? ALWAYS_ACTIVE);
    // Drawn again when the theme flips between light and dark: the SVG carries its colours.
    createEffect(on(polarity, (current) => {
        let cancelled = false;
        const renderMermaid = async () => {
            try {
                setError(null);
                setSvgContent(null);

                await initializeMermaid(current);
                if (cancelled || !mermaidInstance) {
                    return;
                }

                // Normalize the chart text
                const normalizedChart = chart
                    .replace(/<br\s*\/?>/gi, "\n")
                    .replace(/\r\n?/g, "\n")
                    .replace(/\n+$/, "");

                const id = `mermaid-${++mermaidRenderCount}`;
                try {
                    const { svg } = await mermaidInstance.render(id, normalizedChart);
                    if (!cancelled) {
                        setSvgContent(svg);
                    }
                } finally {
                    removeMermaidScratch(id);
                }
            } catch (err: any) {
                console.error("Error rendering mermaid diagram:", err);
                if (!cancelled) {
                    setError(err.message || String(err));
                }
            }
        };

        renderMermaid();
        onCleanup(() => {
            cancelled = true;
        });
    }));

    return (
        <Show
            when={!error()}
            fallback={
                <div class="mermaid error">
                    <div style={{ color: "var(--error-text-color)", "margin-bottom": "8px" }}>
                        {t("mermaid.failed")}
                    </div>
                    <pre style={{ "white-space": "pre-wrap", opacity: 0.7, "font-size": "0.85em" }}>{chart}</pre>
                </div>
            }
        >
            <Show
                when={svgContent()}
                fallback={<div class="mermaid">{t("mermaid.loading")}</div>}
            >
                <div class="mermaid" ref={ref} innerHTML={svgContent()} />
            </Show>
        </Show>
    );
};

const MermaidErrorFallback = ({ error, chart }: { error?: Error; chart: string }) => (
    <div class="mermaid error">
        <div style={{ color: "var(--error-text-color)", "margin-bottom": "8px" }}>{t("mermaid.failed")}</div>
        <pre style={{ "white-space": "pre-wrap", opacity: 0.7, "font-size": "0.85em" }}>{chart}</pre>
    </div>
);

export { Mermaid, MermaidErrorFallback };
