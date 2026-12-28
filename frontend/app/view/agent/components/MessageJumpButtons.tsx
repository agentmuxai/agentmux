// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The two arrows between the person's own messages, the same in the conversation's strip and in Agent History: Up, and
 * directly left of it Next, only while the person stands on an older message. Both views place Up from the right, so
 * Next takes room on its left and Up stays where it is.
 */

import { onCleanup, Show, type Accessor } from "solid-js";
import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { shortcutFor } from "@/app/keybindings";
import type { JumpPhase } from "../hooks/walk-back";
import { JumpToLastMessageButton, keepFocusOnMouseDown } from "./JumpToLastMessageButton";

function NextMessageButton(props: { onClick: () => void; toEnd?: Accessor<boolean>; up: () => HTMLElement | null | undefined }) {
    let el: HTMLButtonElement | undefined;
    // It goes when the person is back at the latest message. Focus on it goes to Up, never nowhere.
    onCleanup(() => {
        if (el && document.activeElement === el) props.up()?.focus({ preventScroll: true });
    });
    const toEnd = () => props.toEnd?.() ?? false;
    const key = () => shortcutFor("agent:message:next");
    return (
        <Button
            ref={(b: HTMLButtonElement) => (el = b)}
            density="compact"
            icon="arrow-down"
            class="agent-jump-next-message"
            data-strip-button
            aria-label={toEnd() ? t("agentJump.toEnd") : t("agentJump.next")}
            {...tip(toEnd() ? t("agentJump.toEndTip", { key: key() }) : t("agentJump.nextTip", { key: key() }), { instant: true })}
            onMouseDown={keepFocusOnMouseDown}
            onClick={() => props.onClick()}
        />
    );
}

export function MessageJumpButtons(props: {
    onPrevious: () => void;
    onNext?: () => void;
    /** The person stands on an older message. */
    showNext?: Accessor<boolean>;
    /** That message is their latest, with more after it than the view shows: Next goes to the end. */
    nextIsEnd?: Accessor<boolean>;
    atOldest?: Accessor<boolean>;
    phase?: Accessor<JumpPhase>;
    /** The Up button, for who has to know where it is (jump-place.ts). */
    upRef?: (el: HTMLElement) => void;
}) {
    let up: HTMLElement | undefined;
    return (
        <>
            <Show when={props.onNext && props.showNext?.()}>
                <NextMessageButton onClick={() => props.onNext?.()} toEnd={props.nextIsEnd} up={() => up} />
            </Show>
            <JumpToLastMessageButton
                ref={(el) => {
                    up = el;
                    props.upRef?.(el);
                }}
                atOldest={props.atOldest}
                phase={props.phase}
                onClick={() => props.onPrevious()}
            />
        </>
    );
}
