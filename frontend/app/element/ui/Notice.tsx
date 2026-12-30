// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import clsx from "clsx";
import { type JSX, Show } from "solid-js";
import { Button } from "./Button";
import { type PromptClass } from "./prompt-class";
import { PromptHeader } from "./PromptFrame";

import "./pane-parts.scss";

/** What a notice says: `accent` (information), `warning`, `danger` (an error) or `success`. */
type NoticeTone = "accent" | "warning" | "danger" | "success";

/**
 * The class a tone is shown as (SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §6): something stopped or failed is
 * Blocked (amber, never red: red is for Confirm), information and success are a Notice. None is an Allow, which
 * would label a message as a question.
 */
const NOTICE_TONE_CLASS: Record<NoticeTone, PromptClass> = {
    accent: "notice",
    success: "notice",
    warning: "blocked",
    danger: "blocked",
};

interface NoticeProps {
    /** Default `accent`. */
    tone?: NoticeTone;
    /** The word beside the icon, in place of the class's own, where that word would mislead. */
    label?: string;
    /** A bold first line above the text. */
    title?: JSX.Element;
    /** Buttons at the end of the box. */
    actions?: JSX.Element;
    /** Shows a quiet Dismiss button after `actions`. */
    onDismiss?: () => void;
    class?: string;
    children?: JSX.Element;
}

/**
 * A message box inside a pane: the frame of its prompt class (a 4px bar in the class colour, the class icon and word
 * at the start, a neutral body in the main text colour; the theme's semantic colours are not tuned for small text on
 * a wash of themselves, the same reason as `Pill`). A `danger` notice is an alert and is announced at once; the others
 * are status messages, read when the reader is next free.
 */
export function Notice(props: NoticeProps): JSX.Element {
    const tone = () => props.tone ?? "accent";
    return (
        <div
            class={clsx("ui-notice", `ui-notice--${tone()}`, props.class)}
            data-prompt-class={NOTICE_TONE_CLASS[tone()]}
            role={tone() === "danger" ? "alert" : "status"}
        >
            <PromptHeader class={NOTICE_TONE_CLASS[tone()]} label={props.label} inline />
            <div class="ui-notice-body">
                <Show when={props.title}>
                    <strong class="ui-notice-title">{props.title}</strong>
                </Show>
                {props.children}
            </div>
            <Show when={props.actions || props.onDismiss}>
                <div class="ui-notice-actions">
                    {props.actions}
                    <Show when={props.onDismiss}>
                        {(dismiss) => (
                            <Button tone="quiet" onClick={() => dismiss()()}>
                                {t("notice.dismiss")}
                            </Button>
                        )}
                    </Show>
                </div>
            </Show>
        </div>
    );
}
