// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The harness logos a link to an agent shows in place of the robot head (link-icon.scss sets their box). One stylesheet
 * holds each logo once, so a link carries only its harness's id in `data-harness`; nothing is fetched and no link holds
 * an SVG.
 */

import claude from "@lobehub/icons-static-svg/icons/claude-color.svg?raw";
import codex from "@lobehub/icons-static-svg/icons/codex-color.svg?raw";
import gemini from "@lobehub/icons-static-svg/icons/gemini-color.svg?raw";
import copilot from "@lobehub/icons-static-svg/icons/copilot-color.svg?raw";
import agy from "@lobehub/icons-static-svg/icons/antigravity-color.svg?raw";
import dsh from "@lobehub/icons-static-svg/icons/deepseek-color.svg?raw";
import grok from "@lobehub/icons-static-svg/icons/grok.svg?raw";
import opencode from "@lobehub/icons-static-svg/icons/opencode.svg?raw";
import hermes from "@lobehub/icons-static-svg/icons/hermesagent.svg?raw";
import pi from "@/app/element/icons/pi.svg?raw";
import muse from "@/app/element/icons/muse-color.svg?raw";

/** Logos drawn in their own colours. */
const COLOURED: Record<string, string> = {
    claude,
    // Without the white tile behind it: the logo itself reads on a dark and a light theme.
    codex: codex.replace(/<path d="[^"]*" fill="#fff"><\/path>/, ""),
    gemini,
    copilot,
    agy,
    dsh,
    // Pi's file has a wide empty border: cut to the drawing, or it shows half the size of the others.
    pi: pi.replace('viewBox="0 0 800 800"', 'viewBox="165 165 470 470"'),
    muse,
};

/** Logos with no colours of their own, drawn in the link's. */
const INKED: Record<string, string> = { grok, opencode, hermes };

const url = (svg: string) => `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
const at = (harness: string) => `a.link-icon--agent[data-harness="${harness}"]::before`;

export function hasMark(harness: string): boolean {
    return Object.hasOwn(COLOURED, harness) || Object.hasOwn(INKED, harness);
}

/** One rule per harness. */
export function markStyles(): string {
    const own = Object.entries(COLOURED).map(([id, svg]) => `${at(id)}{background:${url(svg)} center/contain no-repeat;}`);
    const inked = Object.entries(INKED).map(([id, svg]) => `${at(id)}{background:currentColor;mask:${url(svg)} center/contain no-repeat;}`);
    return [...own, ...inked].join("\n");
}

let styled = false;

/** Puts the logos' stylesheet in the page, the first time a link needs one. */
export function addMarkStyles(): void {
    if (styled || typeof document === "undefined") return;
    styled = true;
    const style = document.createElement("style");
    style.dataset.agentMarks = "";
    style.textContent = markStyles();
    document.head.appendChild(style);
}
