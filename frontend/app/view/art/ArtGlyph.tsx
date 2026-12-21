// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Themed third-party art (written by scripts/gen-art-assets.mjs from the
// vendored originals in third_party/; licences and provenance there) placed
// where a picture says the state faster than its words. Every glyph is
// decorative: the words beside it always carry the meaning, and a glyph
// animates in once when its state arrives, never loops.

import { Show, type JSX } from "solid-js";

import droneSvg from "./hwn/drone.svg?raw";
import checkSvg from "./use-animations/check.svg?raw";
import errorSvg from "./use-animations/error.svg?raw";

import "./art-glyph.scss";

/** The HwN drone picture, for an empty Drone or an empty Runs list. Sized by the caller's stylesheet. */
export function ArtPicture(props: { class?: string }): JSX.Element {
    return <span class={`art-picture${props.class ? ` ${props.class}` : ""}`} aria-hidden="true" innerHTML={droneSvg} />;
}

/** Run and step outcomes that carry a useAnimations glyph: done, and the failed end of the scale. */
const OUTCOME_ART: Record<string, string> = {
    done: checkSvg,
    failed: errorSvg,
    missed: errorSvg,
    error: errorSvg,
};

/** The outcome glyph for a run result or step status, or nothing when the outcome has no picture. */
export function OutcomeGlyph(props: { result: string }): JSX.Element {
    return (
        <Show when={OUTCOME_ART[props.result]}>
            {(svg) => (
                <span class="art-glyph" aria-hidden="true" innerHTML={svg()} />
            )}
        </Show>
    );
}
