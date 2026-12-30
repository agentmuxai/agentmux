// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The header of a card or prompt that has a class: its icon and its label, on a tint of the class colour.
 * The card's own element carries the class `prompt-frame` and `data-prompt-class={cls}`, which paint the 4px bar
 * and the surface; this is the first child of it. A card is never told by colour alone: the icon and the word say
 * the class.
 * docs/specs/SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §2.
 */

import type { JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { PROMPT_CLASS_LOOK, type PromptClass } from "./prompt-class";
import "./prompt-frame.scss";

export function PromptHeader(props: { class: PromptClass; label?: string; inline?: boolean }): JSX.Element {
    const look = () => PROMPT_CLASS_LOOK[props.class];
    return (
        <div class="prompt-frame__head" classList={{ "prompt-frame__head--inline": props.inline }} data-prompt-head>
            <i class={`fa-solid ${look().icon}`} aria-hidden="true" />
            <span class="prompt-frame__label">{props.label ?? t(look().labelKey)}</span>
        </div>
    );
}
