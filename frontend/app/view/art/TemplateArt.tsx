// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One still picture per factory template, from the themed HwN pieces that scripts/gen-art-assets.mjs writes (licence and
// provenance in third_party/). Decorative: the template's name and purpose carry the meaning, and a template with no piece
// here simply shows none.

import { createUniqueId, Show, type JSX } from "solid-js";

import bugSvg from "./hwn/bug.svg?raw";
import certificateSvg from "./hwn/certificate.svg?raw";
import laptopSvg from "./hwn/laptop.svg?raw";
import robotArmSvg from "./hwn/robot-arm.svg?raw";
import scanSvg from "./hwn/scan.svg?raw";
import serverSvg from "./hwn/server.svg?raw";
import shieldLockSvg from "./hwn/shield-lock.svg?raw";

/** Template id to piece. `blank` is drawn as an empty tile. */
const TEMPLATE_ART: Record<string, string> = {
    software: robotArmSvg,
    "software-tried": shieldLockSvg,
    research: scanSvg,
    docs: laptopSvg,
    support: bugSvg,
    personal: certificateSvg,
    "legacy-porting": serverSvg,
    blank: "",
};

/**
 * The piece as this placement draws it: its own gradient ids, because several pictures share a page and a reference into a
 * hidden copy paints nothing; and no `<title>`, which would show as a tooltip over the row.
 */
function inline(svg: string, prefix: string): string {
    return svg
        .replace(/<title>[^<]*<\/title>/g, "")
        .replaceAll('id="rx-', `id="${prefix}rx-`)
        .replaceAll("url(#rx-", `url(#${prefix}rx-`);
}

/** The picture of the template `id`, or nothing. Sized by the caller's stylesheet. */
export function TemplateArt(props: { id: string; class?: string }): JSX.Element {
    const prefix = `art-${createUniqueId()}-`;
    return (
        <Show when={Object.hasOwn(TEMPLATE_ART, props.id)}>
            <span
                class={`template-art${TEMPLATE_ART[props.id] ? "" : " template-art--empty"}${props.class ? ` ${props.class}` : ""}`}
                data-template-art={props.id}
                aria-hidden="true"
                innerHTML={inline(TEMPLATE_ART[props.id], prefix)}
            />
        </Show>
    );
}
