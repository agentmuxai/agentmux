// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * OutputHiddenMarker — the single, consistent affordance shown wherever a
 * tool-output body is render-capped (SPEC_TOOL_OUTPUT_CAP_2026_05_30.md §6).
 * A cap is never silent. Phase 2 makes this click into the full-output
 * pane; for now it is informational (the full output is preserved in state).
 */

import { type JSX } from "solid-js";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

interface OutputHiddenMarkerProps {
    /** How many units were dropped. */
    hidden: number;
    /** Unit noun — "line" for text bodies, "block" for the chunk log,
     *  "result" for result-card lists (search results, …), "row" for tables. */
    noun: "line" | "block" | "result" | "row";
    /** "tail" hides older content (marker sits above the body); "head"
     *  hides later content (marker sits below). Default "tail". */
    from?: "head" | "tail";
}

/** A marker's text: "… 5 earlier lines hidden", with the count and the words in the person's language. */
function markerText(props: OutputHiddenMarkerProps): string {
    const side = props.from === "head" ? "more" : "earlier";
    const count = { count: props.hidden };
    switch (props.noun) {
        case "line":
            return side === "more" ? t("outputHidden.moreLine", count) : t("outputHidden.earlierLine", count);
        case "block":
            return side === "more" ? t("outputHidden.moreBlock", count) : t("outputHidden.earlierBlock", count);
        case "result":
            return side === "more" ? t("outputHidden.moreResult", count) : t("outputHidden.earlierResult", count);
        case "row":
            return side === "more" ? t("outputHidden.moreRow", count) : t("outputHidden.earlierRow", count);
    }
}

export function OutputHiddenMarker(props: OutputHiddenMarkerProps): JSX.Element {
    return (
        <div
            class="agent-output-hidden-marker"
            {...tip(t("outputHidden.tip"))}
        >
            {markerText(props)}
        </div>
    );
}

OutputHiddenMarker.displayName = "OutputHiddenMarker";
