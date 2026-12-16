// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createMemo, type Accessor } from "solid-js";
import { blockRoleColor, isLightThemeActive } from "@/app/block/pane-identity";
import { isKnownTheme } from "@/app/menu/base-menus";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";
import { themeToken } from "@/app/themes/theme-tokens";
import { settledWindowTheme } from "@/app/store/window-appearance";
import { watermarkUrl } from "./watermark-tile";
import { FALLBACK_INK, REFERENCE_SURFACE, rgbToHex, watermarkAlpha, watermarkLevel, WATERMARK_KEY } from "./watermark-tone";

/**
 * The pane surface now: `--main-bg-color` as the body draws it (the theme's, or the person's `window:bgcolor`, which the app sets on
 * the body), else the default theme's of its kind. Read when the theme or that setting changes.
 */
function paneSurface(light: boolean, themeId: string): string {
    // The person's window bgcolor is set on body inline; otherwise the settled theme's own surface from the token table.
    const inline = typeof document === "undefined" ? undefined : document.body?.style.getPropertyValue("--main-bg-color").trim();
    const drawn = inline || (isKnownTheme(themeId) ? themeToken(themeId, "--main-bg-color") : undefined);
    return rgbToHex(drawn) ?? REFERENCE_SURFACE[light ? "light" : "dark"];
}

/**
 * The value of `--agent-watermark` for an agent pane: the CSS `url(...)` of its tile, or undefined (the pane draws none). Set once
 * on the pane root; `.agent-view` paints it as a repeating background (agent-view.scss). No element is added to the pane.
 *
 * It is undefined when the setting is off, while the pane is dormant (its tab is out of sight or its window is minimized: the
 * pane drops the image and gets it back when shown), and when the agent has no name to show. A pane with no colour of its own
 * draws in the muted ink. It follows the setting, the pane's colour and the theme, so a change repaints open panes with no reload.
 * docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4.
 */
export function useAgentWatermark(pane: {
    block: Accessor<Block | undefined>;
    agentName: Accessor<string | undefined>;
    renderDormant: Accessor<boolean>;
}): Accessor<string | undefined> {
    const setting = getSettingsKeyAtom(WATERMARK_KEY);
    const customBackground = getSettingsKeyAtom("window:bgcolor");
    return createMemo(() => {
        const level = watermarkLevel(setting());
        if (level === "off" || pane.renderDormant()) return undefined;
        const light = isLightThemeActive();
        const ink = blockRoleColor(pane.block()?.meta, light, "identity") ?? FALLBACK_INK[light ? "light" : "dark"];
        // The surface is read after the theme's attribute is on the document, and again whenever the theme changes.
        const themeId = settledWindowTheme();
        void customBackground();
        return watermarkUrl(pane.agentName(), ink, watermarkAlpha(level, ink, paneSurface(light, themeId)));
    });
}
