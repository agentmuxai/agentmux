// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * BrainSpinner — the AgentMux mark (the four blocks of the app icon; it was a brain until the icon changed, hence the
 * name) as a reusable loading indicator, fixed and solid. Only the startup splash (index.html's #startup-loading,
 * frontend/app/init/startup-splash.ts) and the window-tab switch cover turn it (`flip`); every other mark, every
 * cover of a single pane and the browser's load mark included, is the fixed logo: a turning mark costs a style
 * recalculation per frame, which the operator saw as lag (#49953; a test lists the places, BrainSpinner.places.test.ts).
 * Turning, each block is a thin box with shaded sides (HTML, since SVG rects join no 3D scene), drawn at 96px; the
 * boxes are built only then, and the fixed mark is the plain SVG.
 * The splash is a single-shot, non-reusable singleton overlay tied to one DOM id; this component can be mounted
 * per-pane, any number of times, each fading independently via the `fading` prop.
 *
 * See docs/specs/REPORT_AGENT_PANE_BLANK_LOAD_BRAIN_INDICATOR_2026_07_04.md.
 */

import type { JSX } from "solid-js";
import markSvg from "@/app/asset/logo-mark.svg?raw";
import "./BrainSpinner.scss";
import { LOGO_BOXES_HTML } from "./logo-flip-boxes";

interface BrainSpinnerProps {
    /** Set true to cross-fade the spinner out. Caller owns unmounting it
     *  after the transition ends (e.g. via a short timeout matching the CSS
     *  duration) — this component only handles the visual fade. */
    fading?: boolean;
    /** Turn the four blocks. Only the window-tab switch cover does; leave it off everywhere else (see above). */
    flip?: boolean;
    class?: string;
}

export const BrainSpinner = (props: BrainSpinnerProps): JSX.Element => {
    return (
        <div
            class={`brain-spinner${props.flip ? " is-flipping" : ""}${props.fading ? " is-fading" : ""}${props.class ? ` ${props.class}` : ""}`}
            aria-hidden="true"
            innerHTML={props.flip ? LOGO_BOXES_HTML : markSvg}
        />
    );
};

BrainSpinner.displayName = "BrainSpinner";
