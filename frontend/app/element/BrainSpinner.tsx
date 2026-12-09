// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * BrainSpinner — the pulsating AgentMux mark (the four blocks of the app icon; it was a brain until the icon
 * changed, hence the name) as a reusable loading
 * indicator. The same asset/animation as the startup splash
 * (index.html's #startup-loading, frontend/app/init/startup-splash.ts), but
 * that one is a single-shot, non-reusable singleton overlay tied to one DOM
 * id — this component can be mounted per-pane instead, any number of times,
 * each fading independently via the `fading` prop.
 *
 * See docs/specs/REPORT_AGENT_PANE_BLANK_LOAD_BRAIN_INDICATOR_2026_07_04.md.
 */

import type { JSX } from "solid-js";
import markSvg from "@/app/asset/logo-mark.svg?raw";
import "./BrainSpinner.scss";

interface BrainSpinnerProps {
    /** Set true to cross-fade the spinner out. Caller owns unmounting it
     *  after the transition ends (e.g. via a short timeout matching the CSS
     *  duration) — this component only handles the visual fade. */
    fading?: boolean;
    /** Show the mark solid and still (no turn, no pulse, full opacity): a pane's loading cover. */
    still?: boolean;
    class?: string;
}

export const BrainSpinner = (props: BrainSpinnerProps): JSX.Element => {
    return (
        <div
            class={`brain-spinner${props.still ? " is-still" : ""}${props.fading ? " is-fading" : ""}${props.class ? ` ${props.class}` : ""}`}
            aria-hidden="true"
            innerHTML={markSvg}
        />
    );
};

BrainSpinner.displayName = "BrainSpinner";
